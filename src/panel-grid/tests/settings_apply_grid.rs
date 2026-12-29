#![forbid(unsafe_code)]

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, BorrowAppContext as _, Focusable as _, TestAppContext};
use hikari_a11y::TableA11yAction;
use hikari_a11y::core::{FoldState as A11yFoldState, VirtualTableSource as _};
use hikari_ass::load_ass;
use hikari_document::{
    Document, DocumentSession, DraftChange, ReloadTarget, Selection, StagedOpen, SubtitleDocument,
};
use hikari_grid_core::{
    GridColumn, GridTagsMode, HiddenBlockKind, PasteConversion, ReadingLimits, RowKind, SplitUnit,
    column,
};
use hikari_hss::{GeneratedAssLine, HssId, IncludeError, IncludeResolver};
use hikari_hss_session::{GeneratedView, IncludeSource, SourceState, open_hss};
use hikari_panel_grid::geometry::filter_field_width;
use hikari_panel_grid::{
    ASK_BAKE, CHANGE_MADE_LINE, GridPanelView, GridView, PANEL_GRID, SplitEveryPreference,
    filter_opened_file, format_column_widths, format_split_every, grid_row_height,
    grid_scroll_position, parse_column_tag_names, parse_column_widths, parse_split_every,
};
use hikari_seams::{AudioMetadata, Timecodes, VideoMetadata};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandRegistry, GeneratedLinesStore, I18nEntity, LiteralMenuItem,
    MediaSessionEntity, MediaSessionHandle, MenuItem, SettingsEntity, SettingsHandle,
    WorkspaceEntity, WorkspaceHandle, install_shell_globals, panel_menu_rows, show_line_in_grid,
};
use hikari_subtitle::{DocumentTime, LineId, LineVisibility, SharedLine};
use hikari_theme::{BuiltinTheme, ThemePicks, UiFont, builtin_resolved};

fn load_doc(ass: &str) -> SubtitleDocument {
    Document::new(load_ass(ass.as_bytes()).document)
}

fn sample_doc() -> SubtitleDocument {
    load_doc(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{\\i1\\b1}First line\n\
         Dialogue: 0,0:00:02.00,0:00:04.00,Sign,,0,0,0,,Second line\n",
    )
}

fn many_lines_doc_with_scroll(count: usize, scroll_position: Option<i32>) -> SubtitleDocument {
    let mut ass =
        String::from("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n");
    if let Some(row) = scroll_position {
        ass.push_str(&format!(
            "[Aegisub Project Garbage]\nScroll Position: {row}\n\n"
        ));
    }
    ass.push_str(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..count {
        ass.push_str(&format!(
            "Dialogue: 0,0:00:{i:02}.00,0:00:{:02}.00,Default,,0,0,0,,Line {i}\n",
            i + 1
        ));
    }
    load_doc(&ass)
}

fn many_lines_doc(count: usize) -> SubtitleDocument {
    many_lines_doc_with_scroll(count, None)
}

#[gpui::test]
fn live_grid_settings_apply_and_reset_all_across_model_and_preferences(cx: &mut TestAppContext) {
    let (settings, grid) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view.set_document(sample_doc(), None, cx);
            view.set_size(800.0, 200.0);
            view.set_lines_on_frame(&[LineId(1)], cx);
            view
        });
        (settings, grid)
    });

    cx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.display_text(0, GridColumn::Cps), "4");
        assert_eq!(g.model.display_text(0, GridColumn::Wraps), "9");
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::GRID_TAGS_MODE, 1i64, cx).unwrap();
            s.set(ids::GRID_TAGS_SWAP_CHARACTER, "*", cx).unwrap();
            s.set(ids::GRID_HIDE_COLUMNS, 3i64, cx).unwrap();
            s.set(ids::GRID_AUTO_HIDE_COLUMNS, false, cx).unwrap();
            s.set(ids::GRID_CPS_WARNING, 12i64, cx).unwrap();
            s.set(ids::GRID_CPS_ERROR, 24i64, cx).unwrap();
            s.set(ids::GRID_LINE_LENGTH, 38i64, cx).unwrap();
            s.set(ids::GRID_MAX_LINES, 3i64, cx).unwrap();
            s.set(ids::GRID_MARK_CURRENT_FRAME, false, cx).unwrap();
            s.set(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS, true, cx)
                .unwrap();
            s.set(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS, true, cx)
                .unwrap();
            s.set(ids::GRID_CHANGE_ACTIVE_ON_SELECTION, false, cx)
                .unwrap();
            s.set(ids::GRID_DUPLICATION_DONT_CHANGE_SELECTION, true, cx)
                .unwrap();
            s.set(ids::GRID_INSERT_START_OFFSET, 150i64, cx).unwrap();
            s.set(ids::GRID_INSERT_END_OFFSET, -50i64, cx).unwrap();
            s.set(ids::GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN, true, cx)
                .unwrap();
            s.set(ids::GRID_SPLIT_FRAMES_BAKE_ANIMATIONS, false, cx)
                .unwrap();
            s.set(ids::GRID_SPLIT_KARAOKE_KEEP_LAYOUT, true, cx)
                .unwrap();
            s.set(ids::GRID_ALIGN_TO_VIDEO_FRAME, true, cx).unwrap();
            s.set(ids::GRID_AUTO_SELECT_LINES_FROM_LAST_TAB, true, cx)
                .unwrap();
            s.set(ids::GRID_LOAD_SORTED_SUBS, true, cx).unwrap();
            s.set(ids::GRID_DONT_CENTER_ACTIVE_LINE, true, cx).unwrap();
            s.set(ids::GRID_FONT, "Inter", cx).unwrap();
            s.set(ids::GRID_FONT_SIZE, 16i64, cx).unwrap();
            s.set(
                ids::GRID_COLUMN_WIDTHS,
                vec![
                    "number 64".to_owned(),
                    "start 110".to_owned(),
                    "text 999".to_owned(),
                    "style -12".to_owned(),
                    "bogus 50".to_owned(),
                ],
                cx,
            )
            .unwrap();
            s.set(ids::GRID_COPY_COLUMNS, i64::from(column::STYLE), cx)
                .unwrap();
            s.set(
                ids::GRID_COPY_COLUMN_TAGS,
                i64::from(column::NAMED_TAGS),
                cx,
            )
            .unwrap();
            s.set(ids::GRID_PASTE_COLUMNS, i64::from(column::TEXT), cx)
                .unwrap();
            s.set(
                ids::GRID_PASTE_COLUMN_TAGS,
                i64::from(column::START_BLOCK),
                cx,
            )
            .unwrap();
            s.set(ids::GRID_COLUMN_TAG_NAMES, " \\i, b , , \\pos ", cx)
                .unwrap();
            s.set(
                ids::GRID_SPLIT_EVERY,
                r#"{"count":25,"unit":"seconds"}"#,
                cx,
            )
            .unwrap();
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.tags_mode(), GridTagsMode::ReplaceWithSymbol);
        assert_eq!(g.model.display_text(0, GridColumn::Text), "*First line");
        assert_eq!(g.model.hidden_columns(), 3);
        assert!(!g.model.auto_hide_columns());
        assert_eq!(
            g.model.reading_limits(),
            ReadingLimits {
                cps_warning: 12,
                cps_error: 24,
                line_length: 38,
                max_lines: 3,
            }
        );
        assert!(g.model.lines_on_frame().is_empty());

        assert_eq!(g.model.display_text(0, GridColumn::Cps), "5");
        assert_eq!(g.model.display_text(0, GridColumn::Wraps), "10");

        let prefs = g.preferences();
        assert!(!prefs.mark_current_frame);
        assert!(prefs.calc_spaces_and_punctuation_for_cps);
        assert!(prefs.calc_spaces_and_punctuation_for_wraps);
        assert!(!prefs.change_active_on_selection);
        assert!(prefs.duplication_dont_change_selection);
        assert_eq!(prefs.insert_start_offset, 150);
        assert_eq!(prefs.insert_end_offset, -50);
        assert!(prefs.set_visible_line_after_full_screen);
        assert!(!prefs.split_frames_bake_animations);
        assert!(prefs.split_karaoke_keep_layout);

        assert!(g.align_to_video_frame());
        assert!(g.auto_select_lines_from_last_tab());
        assert!(g.load_sorted_subs());
        assert!(g.dont_center_active_line());
        assert_eq!(g.row_height(), grid_row_height(cx));

        assert_eq!(
            g.layout.saved_widths().get(&GridColumn::Number),
            Some(&64.0)
        );
        assert_eq!(
            g.layout.saved_widths().get(&GridColumn::Start),
            Some(&110.0)
        );
        assert!(!g.layout.saved_widths().contains_key(&GridColumn::Text));
        assert!(!g.layout.saved_widths().contains_key(&GridColumn::Style));

        assert_eq!(
            prefs.effective_copy_columns(),
            column::STYLE | column::NAMED_TAGS
        );
        assert_eq!(
            prefs.effective_paste_columns(),
            column::TEXT | column::START_BLOCK
        );
        assert_eq!(
            prefs.parsed_column_tag_names(),
            vec![b"i".to_vec(), b"b".to_vec(), b"pos".to_vec()]
        );
        assert_eq!(
            g.split_every_preference(),
            SplitEveryPreference {
                count: 25,
                unit: SplitUnit::Seconds,
            }
        );

        let mut session = DocumentSession::new(sample_doc(), false);
        session.set_selection(Selection::single(LineId(1)));
        let copied = g.copy_selected_columns(&session);
        let copied_str = String::from_utf8_lossy(&copied);
        assert!(copied_str.contains("Default"));
        assert!(copied_str.contains("\\i1"));
        assert!(copied_str.contains("\\b1"));
    });

    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.remember_split_every(
                SplitEveryPreference {
                    count: 15,
                    unit: SplitUnit::Frames,
                },
                cx,
            );
            g.remember_copy_columns(column::ACTOR | column::NAMED_TAGS, Some("fn, \\fs"), cx);
            g.remember_paste_columns(column::EFFECT | column::CLIP, None, cx);
            assert!(g.drag_divider(0, 18.0, cx));
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let s = settings.read(cx);
        assert_eq!(
            parse_split_every(&s.text(ids::GRID_SPLIT_EVERY, WindowId(0))),
            SplitEveryPreference {
                count: 15,
                unit: SplitUnit::Frames,
            }
        );
        assert_eq!(
            s.integer(ids::GRID_COPY_COLUMNS, WindowId(0)),
            i64::from(column::ACTOR)
        );
        assert_eq!(
            s.integer(ids::GRID_COPY_COLUMN_TAGS, WindowId(0)),
            i64::from(column::NAMED_TAGS)
        );
        assert_eq!(s.text(ids::GRID_COLUMN_TAG_NAMES, WindowId(0)), "fn, \\fs");
        assert_eq!(
            s.integer(ids::GRID_PASTE_COLUMNS, WindowId(0)),
            i64::from(column::EFFECT)
        );
        assert_eq!(
            s.integer(ids::GRID_PASTE_COLUMN_TAGS, WindowId(0)),
            i64::from(column::CLIP)
        );
        let stored_widths = parse_column_widths(&s.list(ids::GRID_COLUMN_WIDTHS, WindowId(0)));
        assert_eq!(stored_widths.get(&GridColumn::Number), Some(&82.0));
        assert_eq!(
            format_column_widths(&stored_widths),
            vec!["number 82".to_owned(), "start 110".to_owned()]
        );
    });

    cx.update(|cx| {
        let mut session = DocumentSession::new(sample_doc(), false);
        session.set_selection(Selection::single(LineId(2)));
        grid.update(cx, |g, cx| {
            g.remember_paste_columns(column::STYLE, None, cx);
        });
        grid.read(cx)
            .paste_selected_columns(
                &mut session,
                b"Dialogue: 0,0:00:00.00,0:00:01.00,PastedStyle,,0,0,0,,Ignored",
                &PasteConversion::default(),
            )
            .unwrap();
        assert_eq!(
            session.document().line(LineId(2)).unwrap().style.as_slice(),
            b"PastedStyle"
        );
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::GRID_SPLIT_EVERY, "not-valid-json", cx).unwrap();
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.split_every_preference(), SplitEveryPreference::default());
        assert_eq!(
            format_split_every(SplitEveryPreference {
                count: 0,
                unit: SplitUnit::Seconds
            }),
            r#"{"count":1,"unit":"seconds"}"#
        );
        assert_eq!(
            parse_column_tag_names(" \\fn , , fs "),
            vec![b"fn".to_vec(), b"fs".to_vec()]
        );
    });

    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.set_document(many_lines_doc(60), None, cx);
            g.set_size(800.0, 200.0);
        });
        settings.update(cx, |s, cx| {
            s.set(ids::GRID_DONT_CENTER_ACTIVE_LINE, false, cx).unwrap();
        });
    });
    cx.run_until_parked();

    let centered_y = cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.set_content_y(0.0);
            g.set_selection(Selection::single(LineId(41)), Some(LineId(41)), cx);
            g.reveal_active_row(cx);
            g.layout.content_y
        })
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::GRID_DONT_CENTER_ACTIVE_LINE, true, cx).unwrap();
        });
    });
    cx.run_until_parked();

    let edge_y = cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.set_content_y(0.0);
            g.set_selection(Selection::single(LineId(41)), Some(LineId(41)), cx);
            g.reveal_active_row(cx);
            g.layout.content_y
        })
    });
    assert!(
        centered_y > edge_y,
        "centering active row ({centered_y}) should scroll further down than bottom-edge reveal ({edge_y})"
    );

    cx.update(|cx| {
        settings.update(cx, |s, cx| s.reset_all(cx));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.tags_mode(), GridTagsMode::Show);
        assert_eq!(g.model.hidden_columns(), 0);
        assert!(g.model.auto_hide_columns());
        assert_eq!(g.model.reading_limits(), ReadingLimits::default());
        assert_eq!(g.model.display_text(0, GridColumn::Cps), "5");
        assert_eq!(g.model.display_text(0, GridColumn::Wraps), "5");
        assert!(g.preferences().mark_current_frame);
        assert!(g.preferences().change_active_on_selection);
        assert!(g.preferences().split_frames_bake_animations);
        assert!(!g.align_to_video_frame());
        assert!(!g.auto_select_lines_from_last_tab());
        assert!(!g.load_sorted_subs());
        assert!(!g.dont_center_active_line());
        assert!(g.layout.saved_widths().is_empty());
        assert_eq!(g.preferences().effective_copy_columns(), 0);
        assert_eq!(g.preferences().effective_paste_columns(), 0);
        assert!(g.preferences().column_tag_names.is_empty());
        assert_eq!(g.split_every_preference(), SplitEveryPreference::default());
    });
}

#[gpui::test]
fn grid_keyboard_navigation_extends_and_collapses_selection(cx: &mut TestAppContext) {
    let five_doc = load_doc(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,c\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,d\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e\n",
    );

    let (grid, vcx) = cx.add_window_view(|_window, cx| {
        let mut view = GridView::new(cx);
        view.set_document(five_doc, None, cx);
        view.set_size(800.0, 300.0);
        view
    });

    vcx.update(|window, cx| {
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.run_until_parked();

    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    vcx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.selection().selected.len(), 1);
        assert_eq!(g.model.selection().active, Some(LineId(1)));
        assert_eq!(g.model.display_text(0, GridColumn::Text), "a");
    });

    vcx.simulate_keystrokes("shift-down");
    vcx.simulate_keystrokes("shift-down");
    vcx.run_until_parked();
    vcx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.selection().selected.len(), 3);
        let active = g.model.selection().active.expect("active line");
        let active_row = g.model.row_of(active).expect("active row");
        assert_eq!(g.model.display_text(active_row, GridColumn::Text), "c");
    });

    vcx.simulate_keystrokes("ctrl-a");
    vcx.run_until_parked();
    vcx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.selection().selected.len(), 5);
    });

    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    vcx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.model.selection().selected.len(), 1);
    });
}

#[gpui::test]
fn assistive_clients_select_and_deselect_grid_rows(cx: &mut TestAppContext) {
    let (grid, cx) = cx.add_window_view(|_, cx| {
        let mut view = GridView::new(cx);
        view.set_document(many_lines_doc(4), None, cx);
        view.set_size(800.0, 300.0);
        view
    });
    cx.simulate_accessibility_activation();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let tree = cx
        .update(|window, _| hikari_a11y::capture_tree_from_window(window))
        .expect("active accessibility")
        .expect("accessibility tree");
    assert_eq!(tree.nodes_with_role("Grid").len(), 1);
    let cells = tree.nodes_with_role("GridCell");
    assert!(!cells.is_empty());
    assert!(cells.iter().all(|cell| cell.supports_action("Click")));

    let set_selected = |id: u64, selected: bool, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            grid.update(cx, |grid, cx| {
                grid.handle_a11y_action(
                    TableA11yAction::SetRowSelected {
                        line: hikari_a11y::core::A11yLineKey(id),
                        selected,
                    },
                    window,
                    cx,
                );
                let selection = grid.model.selection();
                (1..=4)
                    .filter(|id| selection.selected.contains(&LineId(*id)))
                    .collect::<Vec<_>>()
            })
        })
    };
    assert_eq!(set_selected(2, true, cx), [2]);
    assert_eq!(set_selected(2, true, cx), [2]);
    assert_eq!(set_selected(3, true, cx), [3]);

    cx.update(|window, cx| {
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.simulate_keystrokes("ctrl-a");
    assert_eq!(set_selected(2, false, cx), [1, 3, 4]);
    assert_eq!(set_selected(2, false, cx), [1, 3, 4]);
}

#[gpui::test]
fn cells_follow_a_theme_switch_and_rows_the_program_font(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        hikari_shell::install_shell_globals(cx);
    });
    let (grid, cx) = cx.add_window_view(|_, cx| {
        let mut view = GridView::new(cx);
        view.set_document(sample_doc(), None, cx);
        view
    });
    let mut shaped_after = |theme: BuiltinTheme| {
        cx.update(|window, cx| {
            let resolved = builtin_resolved(theme, &ThemePicks::default());
            hikari_shell::set_active_theme("test", resolved, cx);
            window.refresh();
        });
        cx.run_until_parked();
        cx.read(|cx| grid.read(cx).shaped_cell_count())
    };
    let first = shaped_after(BuiltinTheme::HighContrastWhite);
    let kept = shaped_after(BuiltinTheme::HighContrastWhite);
    let second = shaped_after(BuiltinTheme::HighContrastBlack);
    let third = shaped_after(BuiltinTheme::HighContrastWhite);
    assert!(first > 0);
    assert_eq!(kept, first, "an unchanged theme keeps the cells");
    assert!(second > kept);
    assert_eq!(third - second, second - kept, "every cell, both ways");

    let height = |cx: &gpui::VisualTestContext| cx.read(|cx| grid.read(cx).layout.geometry);
    let before = height(cx);
    cx.update(|_, cx| UiFont::install("Inter".into(), 20.0, cx));
    cx.run_until_parked();
    let after = height(cx);
    assert!(after.row_height > before.row_height);
    assert_eq!(after.header_height, after.row_height);
}

#[gpui::test]
fn column_header_bounds_sit_directly_above_their_column_cells(cx: &mut TestAppContext) {
    let grid = cx.update(|cx| {
        cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.set_document(sample_doc(), None, cx);
            view.set_size(800.0, 200.0);
            view
        })
    });

    cx.update(|cx| {
        grid.update(cx, |view, cx| {
            let source = view.a11y_source(cx);
            assert!(source.column_count() > 0);
            for col in 0..source.column_count() {
                let [hx, hy, hw, hh] = source.header_bounds(col).expect("header bounds");
                let [cx0, cy0, cw, _] = source.cell_bounds(0, col).expect("first-row cell bounds");
                assert!(hw > 0.0 && hh > 0.0, "column {col} header is empty");
                assert_eq!((hx, hw), (cx0, cw), "column {col} header misaligned");
                assert_eq!(hy + hh, cy0, "column {col} header not above row 0");
            }
        });
    });
}

#[gpui::test]
fn tab_switch_restores_per_document_scroll_and_saved_scroll_position(cx: &mut TestAppContext) {
    let (ws, doc_a, doc_b, panel) = cx.update(|cx| {
        let ws = cx.new(|_| WorkspaceEntity::new());
        let doc_a = ws.update(cx, |w, cx| {
            w.create_unsaved(many_lines_doc_with_scroll(60, Some(7)), cx)
        });
        let doc_b = ws.update(cx, |w, cx| {
            w.create_unsaved(many_lines_doc_with_scroll(60, Some(12)), cx)
        });
        cx.set_global(WorkspaceHandle(ws.clone()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        (ws, doc_a, doc_b, panel)
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert_eq!(panel.read(cx).grid().read(cx).top_visible_row(), 12);
        assert_eq!(grid_scroll_position(doc_b, cx), Some(12));
        assert_eq!(grid_scroll_position(doc_a, cx), None);
    });

    cx.update(|cx| {
        let grid = panel.read(cx).grid().clone();
        grid.update(cx, |g, cx| g.scroll_to_top_row(20, cx));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert_eq!(panel.read(cx).grid().read(cx).top_visible_row(), 20);
        assert_eq!(grid_scroll_position(doc_b, cx), Some(20));
    });

    cx.update(|cx| {
        assert!(ws.update(cx, |w, cx| w.set_active(doc_a, cx)));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert_eq!(panel.read(cx).grid().read(cx).top_visible_row(), 7);
        assert_eq!(grid_scroll_position(doc_a, cx), Some(7));
        assert_eq!(grid_scroll_position(doc_b, cx), Some(20));
    });

    cx.update(|cx| {
        let grid = panel.read(cx).grid().clone();
        grid.update(cx, |g, cx| g.scroll_to_top_row(3, cx));
    });
    cx.run_until_parked();

    cx.update(|cx| {
        assert!(ws.update(cx, |w, cx| w.set_active(doc_b, cx)));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert_eq!(panel.read(cx).grid().read(cx).top_visible_row(), 20);
        assert_eq!(grid_scroll_position(doc_b, cx), Some(20));
        assert_eq!(grid_scroll_position(doc_a, cx), Some(3));
    });

    cx.update(|cx| {
        assert!(ws.update(cx, |w, cx| w.set_active(doc_a, cx)));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert_eq!(panel.read(cx).grid().read(cx).top_visible_row(), 3);
    });
}

#[gpui::test]
fn a_jump_scrolls_to_a_line_out_of_view_and_a_new_active_line_does_not(cx: &mut TestAppContext) {
    let (session, document, panel) = cx.update(|cx| {
        let ws = cx.new(|_| WorkspaceEntity::new());
        let document = ws.update(cx, |w, cx| w.create_unsaved(many_lines_doc(60), cx));
        cx.set_global(WorkspaceHandle(ws.clone()));
        let session = ws.read(cx).active_session_entity().expect("active");
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        (session, document, panel)
    });
    cx.run_until_parked();
    let ids: Vec<LineId> =
        cx.read(|cx| session.read(cx).document().lines().map(|l| l.id).collect());
    let top = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.read(|cx| panel.read(cx).grid().read(cx).top_visible_row())
    };
    let go_to = |row: usize, jump: bool, cx: &mut TestAppContext| {
        cx.update(|cx| {
            session.update(cx, |s, cx| s.set_selection(Selection::single(ids[row]), cx));
            if jump {
                show_line_in_grid(document, ids[row], cx);
            }
        });
        top(cx)
    };
    assert_eq!(go_to(40, false, cx), 0);
    let rows = cx.read(|cx| {
        let layout = &panel.read(cx).grid().read(cx).layout;
        (layout.viewport_height() / layout.geometry.row_height) as usize
    });
    let near_the_middle = 41 - rows / 2;
    assert_eq!(go_to(40, true, cx), near_the_middle);
    assert_eq!(go_to(39, true, cx), near_the_middle);
    assert_eq!(go_to(0, false, cx), near_the_middle);
    assert_eq!(go_to(0, true, cx), 0);
}

#[gpui::test]
fn hidden_lines_leave_the_grid_and_what_commands_act_on(cx: &mut TestAppContext) {
    let mut document = many_lines_doc(3);
    let second = document.lines().nth(1).unwrap().id;
    let mut hidden = (**document.line(second).unwrap()).clone();
    hidden.visibility = LineVisibility::Hidden;
    document.replace_line(SharedLine::new(hidden));
    let grid = cx.update(|cx| {
        cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.set_document(document, None, cx);
            view
        })
    });
    cx.update(|cx| {
        let grid = grid.read(cx);
        assert_eq!(grid.filter.row_count(), 2);
        assert!(!grid.action_lines().unwrap().contains(&second));
    });
}

#[gpui::test]
fn turning_translation_mode_off_hides_the_original_column_after_a_paste(cx: &mut TestAppContext) {
    let after_paste = "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Showtl: Yes\n";
    let turned_off = load_doc(&after_paste.replace("TLMode: Yes\n", ""));
    cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.bind_settings(settings, WindowId(0), cx);
            view.set_document(load_doc(after_paste), None, cx);
            assert!(view.model.show_original());
            view.update_original_columns(
                &turned_off,
                |columns, document, _| columns.turned_off(document),
                cx,
            );
            view.set_document(turned_off, None, cx);
            assert!(!view.model.show_original());
            view
        })
    });
}

#[gpui::test]
fn frame_marks_follow_the_shown_frame_and_unsaved_times(cx: &mut TestAppContext) {
    let (session, media, panel, ids) = cx.update(|cx| {
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(
                load_doc(
                    "[Script Info]\nScriptType: v4.00+\n\n\
                     [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Dialogue: 0,0:00:00.13,0:00:00.60,Default,,0,0,0,,starts at the frame\n\
                     Dialogue: 0,0:00:00.00,0:00:00.13,Default,,0,0,0,,ends at the frame\n\
                     Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,later\n",
                ),
                cx,
            )
        });
        let session = ws.read(cx).active_session_entity().expect("active document");
        let ids: Vec<LineId> = session.read(cx).document().lines().map(|l| l.id).collect();
        cx.set_global(WorkspaceHandle(ws));
        let media = cx.new(|_| MediaSessionEntity::new());
        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    let timecodes = Timecodes::Cfr {
                        fps_num: 24,
                        fps_den: 1,
                        frame_count: 240,
                    };
                    timeline.set_video(None, VideoMetadata::default(), timecodes, Vec::new());
                    timeline.set_current_frame(Some(3));
                },
                cx,
            );
        });
        cx.set_global(MediaSessionHandle(media.clone()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        (session, media, panel, ids)
    });
    cx.run_until_parked();
    let marked = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let lines = panel.read(cx).grid().read(cx).model.lines_on_frame();
            ids.iter().map(|id| lines.contains(id)).collect::<Vec<_>>()
        })
    };
    assert_eq!(marked(cx), [true, false, false]);

    session.update(cx, |session, cx| {
        let change = DraftChange {
            start: Some(DocumentTime::from_microseconds(0)),
            ..DraftChange::default()
        };
        assert!(session.edit_draft(ids[2], &change, cx));
    });
    cx.run_until_parked();
    assert_eq!(marked(cx), [true, false, true]);

    let show = |frame: i64, cx: &mut TestAppContext| {
        media.update(cx, |media, cx| media.set_current_frame(Some(frame), cx));
        cx.run_until_parked();
    };
    media.update(cx, |media, cx| media.play_ms(125, Instant::now(), cx));
    cx.run_until_parked();
    show(48, cx);
    show(132, cx);
    assert_eq!(marked(cx), [true, false, true]);
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(marked(cx), [false, false, true]);

    show(3, cx);
    media.update(cx, |media, cx| media.pause(Instant::now(), cx));
    cx.run_until_parked();
    assert_eq!(marked(cx), [true, false, true]);
}

#[gpui::test]
fn show_video_frames_setting_switches_grid_start_and_end_columns(cx: &mut TestAppContext) {
    let (settings, media, panel) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.set_global(SettingsHandle(settings.clone()));
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(
                load_doc(
                    "[Script Info]\nScriptType: v4.00+\n\n\
                     [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one second\n",
                ),
                cx,
            )
        });
        cx.set_global(WorkspaceHandle(ws));
        let media = cx.new(|_| MediaSessionEntity::new());
        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    let timecodes = Timecodes::Cfr {
                        fps_num: 24,
                        fps_den: 1,
                        frame_count: 240,
                    };
                    timeline.set_video(None, VideoMetadata::default(), timecodes, Vec::new());
                },
                cx,
            );
        });
        cx.set_global(MediaSessionHandle(media.clone()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        (settings, media, panel)
    });
    cx.run_until_parked();

    let times = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let grid = panel.read(cx).grid().read(cx);
            (
                grid.model.display_text(0, GridColumn::Start),
                grid.model.display_text(0, GridColumn::End),
            )
        })
    };

    assert_eq!(
        times(cx),
        ("0:00:01.00".to_owned(), "0:00:02.00".to_owned())
    );

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, true, cx).unwrap();
        });
    });
    cx.run_until_parked();
    assert_eq!(times(cx), ("24".to_owned(), "47".to_owned()));

    cx.update(|cx| {
        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    timeline.set_video(None, VideoMetadata::default(), Timecodes::None, Vec::new());
                },
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert_eq!(
        times(cx),
        ("0:00:01.00".to_owned(), "0:00:02.00".to_owned())
    );

    cx.update(|cx| {
        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    let timecodes = Timecodes::Cfr {
                        fps_num: 24,
                        fps_den: 1,
                        frame_count: 240,
                    };
                    timeline.set_video(None, VideoMetadata::default(), timecodes, Vec::new());
                },
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert_eq!(times(cx), ("24".to_owned(), "47".to_owned()));

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, false, cx)
                .unwrap();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        times(cx),
        ("0:00:01.00".to_owned(), "0:00:02.00".to_owned())
    );
}

#[gpui::test]
fn a_group_description_is_kept_on_enter_and_left_on_escape(cx: &mut TestAppContext) {
    let session = cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(
                load_doc(
                    "[Script Info]\nScriptType: v4.00+\n\n\
                     [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Old\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened],0,0,0,,a\n",
                ),
                cx,
            )
        });
        let session = ws.read(cx).active_session_entity().expect("active document");
        cx.set_global(WorkspaceHandle(ws));
        session
    });
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        GridPanelView::new(&i18n, WindowId(0), cx)
    });
    let texts = |cx: &gpui::VisualTestContext| -> Vec<String> {
        cx.read(|cx| {
            let lines = session.read(cx).document().lines();
            lines
                .map(|l| String::from_utf8_lossy(&l.text).into_owned())
                .collect()
        })
    };
    let description = cx.read(|cx| session.read(cx).document().lines().next().unwrap().id);

    cx.update(|_, cx| {
        let too_long = "é".repeat(498) + "😀😀";
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(too_long));
    });
    let cut_on_a_whole_character = format!("x{}", "é".repeat(498));
    for (keys, title) in [
        ("N e w enter", "New"),
        ("x escape", "New"),
        ("x secondary-v enter", &cut_on_a_whole_character),
    ] {
        cx.update(|window, cx| {
            let grid = panel.read(cx).grid().clone();
            grid.update(cx, |grid, cx| {
                grid.edit_group_description(description, gpui::Point::default(), window, cx);
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        assert_eq!(texts(cx), [title, "a"], "{keys}");
    }
}

#[gpui::test]
fn presses_open_hidden_blocks_groups_and_generated_runs(cx: &mut TestAppContext) {
    let (session, grid, _panel) = cx.update(|cx| {
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(
                load_doc(
                    "[Script Info]\nScriptType: v4.00+\n\n\
                     [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Dialogue: 0,0:00:00.00,0:00:01.00,Default,[hidden],0,0,0,,hidden\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n\
                     Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,group\n\
                     Dialogue: 0,0:00:02.00,0:00:03.00,Default,[tree_closed],0,0,0,,member\n\
                     Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,fx,gen one\n\
                     Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,fx,gen two\n\
                     Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,last\n",
                ),
                cx,
            )
        });
        let session = ws.read(cx).active_session_entity().expect("active document");
        cx.set_global(WorkspaceHandle(ws));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        let grid = panel.read(cx).grid().clone();
        grid.update(cx, |grid, cx| {
            grid.set_size(900.0, 400.0);
            grid.set_fold_generated(true, cx);
        });
        (session, grid, panel)
    });
    cx.run_until_parked();

    let ids: Vec<LineId> =
        cx.read(|cx| session.read(cx).document().lines().map(|l| l.id).collect());
    let shown = |cx: &mut TestAppContext| -> Vec<usize> {
        cx.read(|cx| {
            let grid = grid.read(cx);
            (0..grid.row_count())
                .map(|row| grid.model.row_of(grid.line_at_row(row).unwrap()).unwrap())
                .collect()
        })
    };
    let selection = |cx: &mut TestAppContext| -> (Option<usize>, Vec<usize>) {
        cx.read(|cx| {
            let selection = session.read(cx).selection();
            let row = |id: &LineId| ids.iter().position(|other| other == id).unwrap();
            (
                selection.active.as_ref().map(row),
                selection.selected.iter().map(row).collect(),
            )
        })
    };
    let window = cx.add_window(|_, _| gpui::Empty);
    let press = |x: f32, y: f32, shift: bool, cx: &mut TestAppContext| {
        let modifiers = gpui::Modifiers {
            shift,
            ..Default::default()
        };
        let pressed = window.update(cx, |_, window, cx| {
            grid.update(cx, |grid, cx| {
                grid.handle_press_at(x, y, modifiers, false, window, cx);
            });
        });
        pressed.unwrap();
        cx.run_until_parked();
    };
    let row_height = cx.read(grid_row_height);
    let row_y = |row: usize| row_height * (row as f32 + 1.5);
    let mark_x = 5.0;
    let start_x = 90.0;

    assert_eq!(shown(cx), [1, 2, 4, 6]);
    press(mark_x, row_height + 2.0, false, cx);
    assert_eq!(shown(cx), [0, 1, 2, 4, 6]);
    press(mark_x, row_height + 2.0, false, cx);
    assert_eq!(shown(cx), [1, 2, 4, 6]);

    press(start_x, row_y(1), false, cx);
    assert_eq!(shown(cx), [1, 2, 3, 4, 6]);

    press(start_x, row_y(0), false, cx);
    press(start_x, row_y(4), true, cx);
    assert_eq!(selection(cx), (Some(6), vec![1, 2, 3, 4, 5, 6]));

    let arrow_x = cx.read(|cx| {
        let layout = &grid.read(cx).layout;
        layout.column_x(layout.text_column_index().unwrap()) + 8.0
    });
    press(arrow_x, row_y(3), false, cx);
    assert_eq!(shown(cx), [1, 2, 3, 4, 5, 6]);
    press(start_x, row_y(4), false, cx);
    assert_eq!(selection(cx), (Some(5), vec![5]));
    press(arrow_x, row_y(3), false, cx);
    assert_eq!(shown(cx), [1, 2, 3, 4, 6]);
    assert_eq!(selection(cx), (Some(4), vec![4, 5]));

    session.update(cx, |s, cx| s.set_selection(Selection::single(ids[5]), cx));
    cx.run_until_parked();
    assert_eq!(shown(cx), [1, 2, 3, 4, 5, 6]);

    grid.update(cx, |grid, _| grid.set_size(300.0, row_y(3)));
    let before = selection(cx);
    let bar_y = row_y(3) - 2.0;
    let scrolled = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let layout = &grid.read(cx).layout;
            layout.content_x / layout.max_scroll_x()
        })
    };
    for (x, expected) in [(250.0, 1.0), (1.0, 0.0)] {
        press(x, bar_y, false, cx);
        assert_eq!(scrolled(cx), expected);
        assert_eq!(selection(cx), before);
    }
}

struct Opening;

impl IncludeResolver for Opening {
    fn load(&self, _rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        Ok(b"HikariSub Source 1\n\n@b2b3c4d5 0 1\nstyle: Default\n> La la\n".to_vec())
    }
}

fn load_hss(text: &str) -> SubtitleDocument {
    let includes = IncludeSource {
        root_path: "ep.hss",
        resolver: &Opening,
        unsaved: true,
        folder: None,
    };
    Document::new(open_hss(text.as_bytes(), Some(includes)).document)
}

#[gpui::test]
fn an_hss_shows_what_its_lines_are_and_an_ass_stays_as_it_was(cx: &mut TestAppContext) {
    const EPISODE: &str = "HikariSub Source 1
seed: q4m7d2xa
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
actor: Phil
speaker: Ellie
status: draft
> Hello

@x2b6t7mq 3 4
style: Default
actor: Phil
> Hi

[karaoke r6m2q4za] 5 8
style: Default
~ 0 ki|き
~ 100 mi
/
~ 200 no
kanji-style: Default
kanji:
  3 君の
translation: Your

[note n7c4k2pd]
line: x2b6t7mq
kind: review
> Too short?
";
    let grid = cx.update(|cx| cx.new(GridView::new));
    let show = |doc: SubtitleDocument, cx: &mut TestAppContext| {
        cx.update(|cx| {
            grid.update(cx, |grid, cx| {
                grid.set_document(doc, None, cx);
                grid.set_size(1200.0, 400.0);
                grid.a11y_source(cx);
            });
        });
    };
    let cells = |column: GridColumn, cx: &mut TestAppContext| -> Option<Vec<String>> {
        cx.read(|cx| {
            let grid = grid.read(cx);
            let column = grid.layout.index_of(column)?;
            let rows = 0..grid.row_count();
            Some(rows.map(|row| grid.cell_text(row, column)).collect())
        })
    };

    show(load_hss(EPISODE), cx);
    let kinds: Vec<RowKind> =
        cx.read(|cx| (0..6).map(|r| grid.read(cx).model.row_kind(r)).collect());
    use RowKind::{Dialogue, IncludedLine, KaraokeBlock};
    assert_eq!(
        kinds,
        [
            IncludedLine,
            Dialogue,
            Dialogue,
            KaraokeBlock,
            KaraokeBlock,
            KaraokeBlock
        ]
    );
    assert_eq!(
        cells(GridColumn::Text, cx).unwrap(),
        ["La la", "Hello", "Hi", "kimi no"]
    );
    assert_eq!(
        cells(GridColumn::Speaker, cx).unwrap(),
        ["", "Ellie", "Phil", ""]
    );
    assert_eq!(
        cells(GridColumn::Status, cx).unwrap(),
        ["", "Draft", "", ""]
    );
    assert_eq!(cells(GridColumn::Cps, cx).unwrap()[3], "2");
    assert_eq!(cells(GridColumn::Wraps, cx).unwrap()[3], "6");
    let notes: Vec<usize> = cx.read(|cx| {
        let model = &grid.read(cx).model;
        let count = |row| {
            model
                .source_row(row)
                .map_or(0, |source| source.open_notes.len())
        };
        (0..4).map(count).collect()
    });
    assert_eq!(notes, [0, 0, 1, 0]);

    cx.update(|cx| {
        grid.update(cx, |grid, cx| {
            let block = grid.model.line_at(3).unwrap();
            grid.toggle_fold(block, cx);
        });
    });
    assert_eq!(
        cells(GridColumn::Text, cx).unwrap()[3..],
        ["kimi no", "君の", "Your"]
    );
    assert_eq!(
        cells(GridColumn::Style, cx).unwrap()[4..],
        ["Kanji · Default", "Translation · Default"]
    );

    show(load_hss(&EPISODE.replace("status: draft\n", "")), cx);
    assert_eq!(cells(GridColumn::Status, cx), None);
    assert_eq!(cells(GridColumn::Text, cx).unwrap().len(), 6);
    cx.update(|cx| grid.update(cx, |grid, _| grid.start_document()));
    show(load_hss(EPISODE), cx);
    assert_eq!(cells(GridColumn::Text, cx).unwrap().len(), 4);
    show(sample_doc(), cx);
    assert_eq!(cells(GridColumn::Speaker, cx), None);
    assert!(!cx.read(|cx| grid.read(cx).model.has_source_rows()));
}

#[gpui::test]
fn generated_lines_fold_below_their_source_and_ask_to_bake_before_a_change(
    cx: &mut TestAppContext,
) {
    let asked: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
    let (session, document) = cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
        let ws = cx.new(|_| WorkspaceEntity::new());
        let song = "HikariSub Source 1

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[karaoke r6m2q4za] 5 8
style: Default
~ 0 ki
~ 100 mi

[template t5k2m7qa]
class: syl
style: Default
body:
  $syl
";
        let document = ws.update(cx, |w, cx| w.create_unsaved(load_hss(song), cx));
        let session = ws
            .read(cx)
            .active_session_entity()
            .expect("active document");
        cx.set_global(WorkspaceHandle(ws));
        (session, document)
    });
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        GridPanelView::new(&i18n, WindowId(0), cx)
    });
    let grid = cx.read(|cx| panel.read(cx).grid().clone());
    grid.update(cx, |grid, cx| {
        grid.set_tags_mode(GridTagsMode::Show, "☀", cx)
    });
    let line = |start: i64, text: &str| GeneratedAssLine {
        comment: false,
        layer: 1,
        start: DocumentTime::from_microseconds(start),
        end: DocumentTime::from_microseconds(start + 500_000),
        style: "Default".to_owned(),
        actor: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        effect: "fx".to_owned(),
        text: text.to_owned(),
        extradata: Vec::new(),
        place: None,
    };
    let source = HssId::parse("r6m2q4za").unwrap();
    let tagged = r"{\an5\pos(584,52)\t(800,900,\fscx120)}m{\r}i";
    let shape = r"{\pos(5,5)\p1}m 0 0 l 9 9{\p0}";
    let both = vec![line(6_000_000, tagged), line(5_000_000, shape)];
    let view_of = |made: &[GeneratedAssLine]| GeneratedView {
        lines: Arc::new([(source.clone(), made.to_vec())].into()),
        sources: Arc::new([(source.clone(), SourceState::Ready)].into()),
        ..GeneratedView::default()
    };
    let view = view_of(&both);
    cx.update(|window, cx| {
        let log = Arc::clone(&asked);
        cx.update_global(|commands: &mut CommandRegistry, _| {
            commands.register_handler(ASK_BAKE, move |args, _, _| {
                log.lock().unwrap().push(args.clone());
                Ok(serde_json::Value::Null)
            });
            let log = Arc::clone(&asked);
            commands.register_handler(CHANGE_MADE_LINE, move |args, _, _| {
                log.lock()
                    .unwrap()
                    .push(serde_json::json!({ "change": args }));
                Ok(serde_json::Value::Null)
            });
            for id in [
                "GRID_PASTE_COLUMNS",
                "GLOBAL_PREVIOUS_FRAME",
                "GLOBAL_NEXT_FRAME",
            ] {
                commands.register_handler(id, move |_, _, _| panic!("{id} ran"));
            }
        });
        let store = GeneratedLinesStore::global(cx);
        store.update(cx, |store, cx| store.set(document, Some(view), cx));
        window.focus(&grid.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    let cells = |column: GridColumn, cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            grid.update(cx, |grid, cx| {
                grid.a11y_source(cx);
                let column = grid.layout.index_of(column).unwrap();
                let rows = 0..grid.row_count();
                rows.map(|row| grid.cell_text(row, column)).collect()
            })
        })
    };
    let states = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            grid.update(cx, |grid, cx| {
                let rows = 0..grid.row_count();
                let source = grid.a11y_source(cx);
                rows.map(|row| source.row_state_text(row)).collect()
            })
        })
    };
    let made = "2 generated lines, template syl";
    assert_eq!(cells(GridColumn::Text, cx), ["Hello", "kimi"]);
    assert!(states(cx)[1].contains(made));

    cx.simulate_keystrokes("end right down");
    let unfolded = ["Hello", "kimi", "☀m☀i", "Drawing"];
    assert_eq!(cells(GridColumn::Text, cx), unfolded);
    let karaoke = cx.read(|cx| session.read(cx).document().lines().nth(1).unwrap().id);
    let before = cx.read(|cx| session.read(cx).document().clone());
    assert_eq!(
        cx.read(|cx| session.read(cx).selection().selected.clone()),
        [karaoke].into()
    );
    cx.simulate_keystrokes("ctrl-c");
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    let copied = copied.expect("a generated Line copies");
    assert!(copied.contains(tagged) && copied.lines().count() == 1);
    cx.simulate_keystrokes("ctrl-x backspace f2 down enter b");
    cx.update(|window, cx| {
        let paste = "GRID_PASTE_COLUMNS";
        CommandRegistry::dispatch_global(paste, &serde_json::Value::Null, Some(window), cx).unwrap()
    });
    cx.run_until_parked();
    let typed = |index: usize, key: &str, text: Option<&str>| serde_json::json!({ "line": karaoke.0, "index": index, "key": key, "text": text });
    assert_eq!(
        *asked.lock().unwrap(),
        [
            serde_json::json!({ "line": karaoke.0, "index": 0, "then": "GRID_CUT" }),
            typed(0, "backspace", None),
            serde_json::json!({ "change": { "line": karaoke.0, "index": 0 } }),
            typed(1, "enter", Some("\n")),
            typed(1, "b", Some("b")),
            serde_json::json!({ "line": karaoke.0, "index": 1, "then": "GRID_PASTE_COLUMNS" }),
        ]
    );
    assert!(cx.read(|cx| session.read(cx).document().lines().eq(before.lines())));

    let show = |shown: bool, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let store = GeneratedLinesStore::global(cx);
            store.update(cx, |store, cx| store.set_shown(document, shown, cx));
        });
        cx.run_until_parked();
    };
    show(false, cx);
    assert_eq!(cells(GridColumn::Text, cx), ["Hello", "kimi"]);
    assert!(!states(cx)[1].contains(made));
    assert_eq!(cx.read(|cx| grid.read(cx).current_row()), Some(1));
    show(true, cx);
    assert_eq!(cells(GridColumn::Text, cx), unfolded, "it stays unfolded");

    cx.simulate_keystrokes("down down");
    cx.update(|_, cx| {
        let store = GeneratedLinesStore::global(cx);
        let fewer = view_of(&both[..1]);
        store.update(cx, |store, cx| store.set(document, Some(fewer), cx));
    });
    cx.run_until_parked();
    assert_eq!(cells(GridColumn::Text, cx), unfolded[..3]);
    assert_eq!(cx.read(|cx| grid.read(cx).current_row()), Some(2));

    cx.simulate_keystrokes("left");
    assert_eq!(cells(GridColumn::Text, cx), ["Hello", "kimi"]);
    assert_eq!(cx.read(|cx| grid.read(cx).current_row()), Some(1));
}

#[gpui::test]
fn keyframe_and_video_commands_use_the_open_video(cx: &mut TestAppContext) {
    let (session, media, _panel) = cx.update(|cx| {
        install_shell_globals(cx);
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(
                load_doc(
                    "[Script Info]\nScriptType: v4.00+\n\n\
                     [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Dialogue: 0,0:00:00.90,0:00:01.90,Default,,0,0,0,,first\n\
                     Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,second\n",
                ),
                cx,
            )
        });
        let session = ws.read(cx).active_session_entity().expect("active document");
        cx.set_global(WorkspaceHandle(ws));
        let media = cx.new(|_| MediaSessionEntity::new());
        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    let timecodes = Timecodes::Cfr {
                        fps_num: 24,
                        fps_den: 1,
                        frame_count: 240,
                    };
                    let video = VideoMetadata {
                        duration_ms: 10_000,
                        ..VideoMetadata::default()
                    };
                    timeline.set_video(None, video, timecodes, vec![0, 24, 48]);
                    timeline.set_current_frame(Some(125));
                },
                cx,
            );
        });
        cx.set_global(MediaSessionHandle(media.clone()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        (session, media, panel)
    });
    cx.run_until_parked();
    let run = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| CommandRegistry::dispatch_global(id, &serde_json::Value::Null, None, cx))
            .expect("registered command");
        cx.run_until_parked();
    };
    let times = |cx: &mut TestAppContext| -> Vec<i64> {
        cx.read(|cx| {
            let document = session.read(cx).document();
            let line = document.lines().next().expect("first line");
            [&line.start, &line.end]
                .map(|time| time.value.microseconds() / 1_000)
                .to_vec()
        })
    };
    let first = cx.read(|cx| session.read(cx).document().lines().next().unwrap().id);
    session.update(cx, |s, cx| s.set_selection(Selection::single(first), cx));

    run("GLOBAL_SNAP_WITH_START", cx);
    assert_eq!(times(cx), [900, 1900], "snapping needs audio");
    media.update(cx, |media, cx| {
        media.update_timeline(
            |timeline| timeline.set_audio(None, AudioMetadata::default()),
            cx,
        );
    });
    run("GLOBAL_SNAP_WITH_START", cx);
    run("GLOBAL_SNAP_WITH_END", cx);
    let snapped = times(cx);
    assert!((959..=1000).contains(&snapped[0]), "{snapped:?}");
    assert!((1959..=2000).contains(&snapped[1]), "{snapped:?}");

    let saved_text = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let line = session.read(cx).document().lines().next().unwrap().clone();
            String::from_utf8_lossy(&line.text).into_owned()
        })
    };
    session.update(cx, |s, cx| while s.undo(cx) {});
    session.update(cx, |s, cx| {
        assert!(s.edit_draft_text(first, b"still typing".to_vec(), cx));
    });
    run("GLOBAL_SNAP_WITH_START", cx);
    assert_eq!(times(cx), [snapped[0], 1900]);
    assert_eq!(saved_text(cx), "still typing");
    assert!(session.update(cx, |s, cx| s.undo(cx)));
    assert_eq!(times(cx), [900, 1900], "one undo step");
    assert_eq!(saved_text(cx), "first", "one undo step");

    let select_from_video = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let commands = cx.global::<CommandRegistry>();
            commands.availability("GLOBAL_SELECT_FROM_VIDEO", cx)
        })
    };
    assert_eq!(select_from_video(cx), CommandAvailability::Enabled);
    run("GLOBAL_SELECT_FROM_VIDEO", cx);
    let selected = cx.read(|cx| session.read(cx).selection().active);
    assert_ne!(selected, Some(first));

    session.update(cx, |s, cx| s.set_selection(Selection::single(first), cx));
    media.update(cx, |media, cx| {
        media.update_timeline(|timeline| timeline.set_current_frame(Some(239)), cx);
    });
    run("GRID_INSERT_BEFORE_WITH_VIDEO_FRAME", cx);
    assert_eq!(times(cx), [9950, 10_000], "the last frame has an end");

    media.update(cx, |media, cx| {
        media.update_timeline(|timeline| timeline.clear_video(), cx);
    });
    assert_ne!(select_from_video(cx), CommandAvailability::Enabled);
}

#[test]
fn the_filter_field_shares_the_header_and_leaves_when_it_does_not_fit() {
    let label = 150.0;
    for (room, beside, width) in [
        (f32::INFINITY, 0.0, Some(240.0)),
        (180.7, 0.0, Some(180.0)),
        (300.0, label, Some(150.0)),
        (200.0, label, None),
        (0.0, 0.0, None),
    ] {
        assert_eq!(filter_field_width(room, beside), width, "{room} {beside}");
    }
}

#[gpui::test]
fn each_window_has_its_own_grid_and_commands_act_in_the_active_one(cx: &mut TestAppContext) {
    let (first, second) = (WindowId(0), WindowId(1));
    let (workspace, first_grid, second_grid) = cx.update(|cx| {
        install_shell_globals(cx);
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace.clone()));
        workspace.update(cx, |w, cx| {
            w.create_unsaved(sample_doc(), cx);
            w.activate_window(second, cx);
            w.create_unsaved(sample_doc(), cx);
        });
        let i18n = cx.new(|_| I18nEntity::bundled());
        let [first_grid, second_grid] =
            [first, second].map(|window| cx.new(|cx| GridPanelView::new(&i18n, window, cx)));
        (workspace, first_grid, second_grid)
    });
    cx.run_until_parked();
    let rows = |panel: &gpui::Entity<GridPanelView>, cx: &mut TestAppContext| {
        cx.read(|cx| panel.read(cx).grid().read(cx).model.row_count())
    };
    let remove_first_line = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let session = workspace
                .read(cx)
                .active_session_entity()
                .expect("document");
            let line = session.read(cx).document().lines().next().unwrap().id;
            session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx));
            let args = serde_json::Value::Null;
            CommandRegistry::dispatch_global("GLOBAL_REMOVE_LINES", &args, None, cx)
                .expect("remove");
            CommandRegistry::dispatch_global("GRID_HIDE_LAYER", &args, None, cx)
                .expect("the active window's grid");
        });
        cx.run_until_parked();
    };
    let all = rows(&first_grid, cx);
    assert_eq!(all, 2);
    assert_eq!(rows(&second_grid, cx), all);

    remove_first_line(cx);
    assert_eq!(
        [rows(&first_grid, cx), rows(&second_grid, cx)],
        [all, all - 1]
    );

    workspace.update(cx, |w, cx| {
        w.discard_window(second, first, cx);
    });
    drop(second_grid);
    cx.run_until_parked();
    remove_first_line(cx);
    assert_eq!(rows(&first_grid, cx), all - 1);
}

#[gpui::test]
fn filter_after_loading_hides_lines_of_opened_files_but_not_of_reloads(cx: &mut TestAppContext) {
    let staged = |replaces| {
        StagedOpen {
        path: "signs.ass".into(),
        loaded: load_ass(
            b"[Script Info]\nScriptType: v4.00+\n\n\
              [V4+ Styles]\nFormat: Name, Fontname, Fontsize\n\
              Style: Default,Arial,20\nStyle: Sign,Arial,20\n\n\
              [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
              Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,b\n",
        ),
        file_bytes: Vec::new(),
        replaces,
    }
    };
    cx.update(|cx| {
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.set_global(SettingsHandle(settings.clone()));
        let workspace = cx.new(|_| WorkspaceEntity::new());
        workspace.update(cx, |w, _| {
            w.set_opened_file_hook(Rc::new(filter_opened_file))
        });
        let open = |replaces, cx: &mut gpui::App| {
            workspace.update(cx, |w, cx| {
                let id = w.activate_staged(staged(replaces), cx).expect("opens");
                let session = w.session(id, cx).expect("session");
                let hidden: Vec<bool> = session
                    .document()
                    .lines()
                    .map(|line| line.visibility == LineVisibility::Hidden)
                    .collect();
                let reload = ReloadTarget {
                    document: id,
                    expected_generation: w.generation(id),
                    expected_revision: session.revision(),
                };
                (hidden, reload)
            })
        };
        settings.update(cx, |s, cx| {
            s.set(ids::GRID_FILTER_BY, 1i64, cx).unwrap();
            s.set(ids::GRID_FILTER_STYLES, vec!["Sign".to_owned()], cx)
                .unwrap();
        });
        assert_eq!(open(None, cx).0, [false, false]);

        settings.update(cx, |s, cx| {
            s.set(ids::GRID_FILTER_AFTER_LOAD, true, cx).unwrap();
        });
        let (hidden, reload) = open(None, cx);
        assert_eq!(hidden, [false, true]);
        assert_eq!(open(Some(reload), cx).0, [false, false]);
    });
}

#[gpui::test]
fn hiding_the_selected_line_moves_on_to_the_next_one(cx: &mut TestAppContext) {
    let (session, _panel) = cx.update(|cx| {
        install_shell_globals(cx);
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace.clone()));
        workspace.update(cx, |w, cx| w.create_unsaved(many_lines_doc(5), cx));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        let session = workspace.read(cx).active_session_entity().expect("active");
        (session, panel)
    });
    let ids: Vec<LineId> =
        cx.read(|cx| session.read(cx).document().lines().map(|l| l.id).collect());
    cx.update(|cx| {
        session.update(cx, |s, cx| {
            s.set_selection(Selection::single(ids[1]), cx);
        });
        CommandRegistry::dispatch_global("GRID_HIDE_SELECTED", &Default::default(), None, cx)
            .expect("hide the selected line");
    });
    cx.run_until_parked();
    let active = cx.read(|cx| session.read(cx).selection().active);
    assert_eq!(active, Some(ids[2]));
}

#[gpui::test]
fn a_command_run_by_a_grid_key_can_read_the_grid_panel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
    });
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        GridPanelView::new(&i18n, WindowId(0), cx)
    });
    let saved = Arc::new(AtomicBool::new(false));
    cx.update(|window, cx| {
        let (read, saved) = (panel.clone(), Arc::clone(&saved));
        cx.global_mut::<CommandRegistry>()
            .register_handler("GLOBAL_SAVE_SUBS", move |_, _, cx| {
                let _ = read.read(cx).grid();
                saved.store(true, Ordering::Relaxed);
                Ok(serde_json::Value::Null)
            });
        let grid = panel.read(cx).grid().read(cx).focus_handle(cx);
        window.focus(&grid, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-s");
    assert!(saved.load(Ordering::Relaxed));
}

#[gpui::test]
fn the_move_hotkey_shows_the_new_order_and_keeps_the_moved_line_active(cx: &mut TestAppContext) {
    let session = cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace.clone()));
        workspace.update(cx, |w, cx| w.create_unsaved(many_lines_doc(4), cx));
        workspace.read(cx).active_session_entity().expect("active")
    });
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        GridPanelView::new(&i18n, WindowId(0), cx)
    });
    let ids: Vec<LineId> =
        cx.read(|cx| session.read(cx).document().lines().map(|l| l.id).collect());
    cx.update(|window, cx| {
        session.update(cx, |s, cx| s.set_selection(Selection::single(ids[1]), cx));
        let grid = panel.read(cx).grid().read(cx).focus_handle(cx);
        window.focus(&grid, cx);
    });
    cx.run_until_parked();
    let shown = |cx: &gpui::VisualTestContext| {
        cx.read(|cx| {
            let model = &panel.read(cx).grid().read(cx).model;
            let rows: Vec<_> = (0..4).filter_map(|row| model.line_at(row)).collect();
            (rows, session.read(cx).selection().active)
        })
    };
    cx.simulate_keystrokes("alt-down");
    let moved_down = vec![ids[0], ids[2], ids[1], ids[3]];
    assert_eq!(shown(cx), (moved_down, Some(ids[1])));
    cx.simulate_keystrokes("alt-up");
    assert_eq!(shown(cx), (ids.clone(), Some(ids[1])));

    let can_move = |cx: &gpui::VisualTestContext| {
        cx.read(|cx| {
            ["GRID_MOVE_UP", "GRID_MOVE_DOWN"].map(|id| {
                cx.global::<CommandRegistry>()
                    .availability(id, cx)
                    .is_enabled()
            })
        })
    };
    assert_eq!(can_move(cx), [true, true]);
    cx.simulate_keystrokes("alt-up");
    assert_eq!(can_move(cx), [false, true]);
    cx.update(|_, cx| {
        session.update(cx, |s, cx| s.set_selection(Selection::single(ids[3]), cx));
    });
    assert_eq!(can_move(cx), [true, false]);
    let grid = cx.read(|cx| panel.read(cx).grid().clone());
    cx.update(|_, cx| grid.update(cx, |g, cx| g.set_filter_text("Line 3", cx)));
    assert_eq!(can_move(cx), [false, false]);
}

#[gpui::test]
fn the_panel_menu_hides_lines_by_the_style_its_row_names(cx: &mut TestAppContext) {
    fn style_row(items: &[MenuItem], name: &str) -> Option<LiteralMenuItem> {
        items.iter().find_map(|item| match item {
            MenuItem::Literal(row) if row.label == name => Some((**row).clone()),
            MenuItem::Submenu { items, .. } => style_row(items, name),
            _ => None,
        })
    }
    cx.update(|cx| {
        install_shell_globals(cx);
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace.clone()));
        workspace.update(cx, |w, cx| {
            let styled = "[Script Info]\nScriptType: v4.00+\n\n\
                 [V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Sign,Arial,20\n\n\
                 [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,a\n";
            w.create_unsaved(load_doc(styled), cx);
        });
        let i18n = cx.new(|_| I18nEntity::bundled());
        let _panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        for held in [true, false] {
            let row = style_row(&panel_menu_rows(PANEL_GRID, cx), "Sign").expect("style row");
            assert_eq!(row.checked, Some(!held));
            CommandRegistry::dispatch_global(&row.command_id, &row.args, None, cx)
                .expect("the row's command");
            let row = style_row(&panel_menu_rows(PANEL_GRID, cx), "Sign").expect("style row");
            assert_eq!(row.checked, Some(held));
        }
    });
}

#[gpui::test]
fn clicking_group_disclosure_in_number_column_toggles_nested_groups_without_duplicate_block_marks(
    cx: &mut TestAppContext,
) {
    let (session, grid, _panel) = cx.update(|cx| {
        install_shell_globals(cx);
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(
                load_doc(
                    "[Script Info]\nScriptType: v4.00+\n\n\
                     [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Outer\n\
                     Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_opened][tree_description],0,0,0,,Inner\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened][tree_closed],0,0,0,,m1\n\
                     Dialogue: 0,0:00:02.00,0:00:03.00,Default,[tree_opened][tree_closed],0,0,0,,m2\n\
                     Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,after\n\
                     Dialogue: 0,0:00:04.00,0:00:05.00,Default,[hidden],0,0,0,,filtered\n\
                     Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,end\n",
                ),
                cx,
            )
        });
        let session = ws.read(cx).active_session_entity().expect("active document");
        cx.set_global(WorkspaceHandle(ws));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        let grid = panel.read(cx).grid().clone();
        grid.update(cx, |grid, _| {
            grid.set_size(900.0, 400.0);
        });
        (session, grid, panel)
    });
    cx.run_until_parked();

    let shown = |cx: &mut TestAppContext| -> Vec<usize> {
        cx.read(|cx| {
            let grid = grid.read(cx);
            (0..grid.row_count())
                .map(|row| grid.model.row_of(grid.line_at_row(row).unwrap()).unwrap())
                .collect()
        })
    };
    let window = cx.add_window(|_, _| gpui::Empty);
    let press = |x: f32, y: f32, cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                grid.update(cx, |grid, cx| {
                    grid.handle_press_at(x, y, gpui::Modifiers::default(), false, window, cx);
                });
            })
            .unwrap();
        cx.run_until_parked();
    };

    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            assert!(g.model.is_filtered());
            assert_eq!(g.model.block_mark(0), HiddenBlockKind::None);
            assert_eq!(g.model.block_mark(1), HiddenBlockKind::None);
            assert_eq!(g.model.block_mark(4), HiddenBlockKind::Hidden);
            assert_eq!(g.model.group_member_count(0), 2);
            assert_eq!(g.model.group_member_count(1), 2);
            let text_col = g.layout.text_column_index().unwrap();
            let src = g.a11y_source(cx);
            assert_eq!(src.fold_state(0, text_col), A11yFoldState::Expanded);
            assert_eq!(src.fold_state(1, text_col), A11yFoldState::Collapsed);
        });
    });

    let row_height = cx.read(grid_row_height);
    let row_y = |row: usize| row_height * (row as f32 + 1.5);
    let number_chevron_x = cx.read(|cx| {
        let layout = &grid.read(cx).layout;
        let num_col = layout.index_of(GridColumn::Number).unwrap();
        layout.column_x(num_col) + 12.0
    });

    assert_eq!(shown(cx), [0, 1, 4, 6]);
    press(number_chevron_x, row_y(1), cx);
    assert_eq!(shown(cx), [0, 1, 2, 3, 4, 6]);
    press(number_chevron_x, row_y(0), cx);
    assert_eq!(shown(cx), [0, 4, 6]);
    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            assert!(g.model.group_closed(0));
            assert_eq!(g.model.block_mark(0), HiddenBlockKind::None);
            let text_col = g.layout.text_column_index().unwrap();
            assert_eq!(
                g.a11y_source(cx).fold_state(0, text_col),
                A11yFoldState::Collapsed
            );
        });
    });

    let outer_id = cx.read(|cx| session.read(cx).document().lines().next().unwrap().id);
    window
        .update(cx, |_, window, cx| {
            grid.update(cx, |grid, cx| {
                grid.handle_a11y_action(
                    TableA11yAction::SetFoldExpanded {
                        line: hikari_a11y::core::A11yLineKey(outer_id.0),
                        expanded: true,
                    },
                    window,
                    cx,
                );
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(shown(cx), [0, 1, 2, 3, 4, 6]);
}
