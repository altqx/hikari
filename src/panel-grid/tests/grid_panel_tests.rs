use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gpui::{AppContext as _, Modifiers};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Document, Selection, SubtitleDocument};
use hikari_grid_core::{
    ComparisonKind, GridColumn, GridTagsMode, LineComparison, LineTableModel, MarkColour, Rgb,
    RowMark, theme_label_colours,
};
use hikari_i18n::Pseudo;
use hikari_panel_grid::{
    GridClickEvent, GridGeometry, GridPalette, GridPanelRegistration, GridPanelView, GridView,
    MINIMAP_WIDTH, PANEL_GRID, SCROLLBAR_ROOM, ScrollbarMode, collect_gutter_row_marks,
    column_header_ftl, column_tooltip_ftl, comparison_background, number_label_ink,
    spell_marks_adapter,
};
use hikari_seams::{
    EditorField, ProblemMarker, ProblemMarkersSnapshot, ProblemSeverity, RowMarksSnapshot,
    SpellCheckStatus, SpellChecker, SpellMark, SpellMarkKind, SpellWordTier, Timecodes,
    VideoMetadata,
};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    CommandRegistry, I18nEntity, MediaSessionEntity, MediaSessionHandle, PanelRegistration,
    ProblemsEntity, ProblemsHandle, ServiceRegistryGlobal, SettingsEntity, WorkspaceEntity,
    WorkspaceHandle, assert_pseudo_localized, install_shell_globals, set_active_theme,
};
use hikari_subtitle::{Line, LineId, SubtitleFormat};
use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};
use serde_json::json;

fn load_doc(ass: &str) -> SubtitleDocument {
    Document::new(load_ass(ass.as_bytes()).document)
}

fn generate_doc(count: usize) -> SubtitleDocument {
    let mut script = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..count {
        let start_cs = i * 100;
        let end_cs = start_cs + 100;
        let fmt = |cs: usize| {
            let h = cs / 360_000;
            let m = (cs / 6_000) % 60;
            let s = (cs / 100) % 60;
            let c = cs % 100;
            format!("{h}:{m:02}:{s:02}.{c:02}")
        };
        script.push_str(&format!(
            "Dialogue: 0,{},{},Default,Actor,10,20,30,fx,Line {} text\n",
            fmt(start_cs),
            fmt(end_cs),
            i + 1
        ));
    }
    load_doc(&script)
}

// parity: LineGridTest::geometryMapsScrollToRows
#[test]
fn geometry_maps_scroll_to_rows() {
    let g = GridGeometry::new(20.0, 20.0);
    assert_eq!(g.first_visible_row(0.0), 0);
    assert_eq!(g.first_visible_row(39.9), 1);
    assert_eq!(g.visible_row_count(0.0, 100.0, 1000), 4);
    assert_eq!(g.visible_row_count(10.0, 100.0, 1000), 5);
    assert_eq!(g.visible_row_count(0.0, 100.0, 2), 2);
    assert_eq!(g.visible_row_count(0.0, 15.0, 1000), 0);
    assert_eq!(g.visible_row_count(5000.0, 100.0, 10), 0);
    assert_eq!(g.row_at(10.0, 0.0, 1000), None);
    assert_eq!(g.row_at(25.0, 0.0, 1000), Some(0));
    assert_eq!(g.row_at(25.0, 40.0, 1000), Some(2));
    assert_eq!(g.row_at(99.0, 0.0, 3), None);
    assert_eq!(g.content_height(1000), 20_020.0);
}

// parity: LineGridTest::comparisonBackgrounds
#[test]
fn comparison_backgrounds() {
    let colours = [
        Rgb::new(0x00, 0xFF, 0x00),
        Rgb::new(0x27, 0x2B, 0x32),
        Rgb::new(0x3A, 0x3E, 0x45),
        Rgb::new(0x00, 0x31, 0x76),
        Rgb::new(0x36, 0x62, 0xA1),
    ];
    let sel = Colour::from_rgba(0x87, 0x91, 0xFD, 75);
    assert!(comparison_background(ComparisonKind::None, false, false, &colours, sel).is_none());
    assert_eq!(
        comparison_background(ComparisonKind::Mismatch, false, false, &colours, sel),
        Some(Colour::from_rgba(0x27, 0x2B, 0x32, 255))
    );
    assert_eq!(
        comparison_background(ComparisonKind::Match, false, false, &colours, sel),
        Some(Colour::from_rgba(0x3A, 0x3E, 0x45, 255))
    );
    assert_eq!(
        comparison_background(ComparisonKind::Mismatch, true, false, &colours, sel),
        Some(Colour::from_rgba(0x00, 0x31, 0x76, 255))
    );
    assert_eq!(
        comparison_background(ComparisonKind::Match, true, false, &colours, sel),
        Some(Colour::from_rgba(0x36, 0x62, 0xA1, 255))
    );
    let blended = comparison_background(ComparisonKind::Mismatch, false, true, &colours, sel)
        .expect("blended");
    assert_ne!(blended, Colour::from_rgba(0x27, 0x2B, 0x32, 255));
}

// parity: LineGridTest::numberDigitsReadOnTheirLabel
#[test]
fn number_digits_read_on_their_label() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let labels = theme_label_colours(resolved.theme_type.is_dark());
        for label in labels {
            let bg = Colour::from_rgba(label.r, label.g, label.b, 255);
            let ink = number_label_ink(label, &resolved.roles);
            assert!(
                ink.contrast_ratio(bg) >= 4.5,
                "{builtin:?}: low contrast {:.2}",
                ink.contrast_ratio(bg)
            );
        }
    }
}

// parity: LineGridTest::changedLineMarkTakesThemeRoles
#[test]
fn changed_line_mark_takes_theme_roles() {
    let dark = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
    let light = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    let dark_palette = GridPalette::from_theme(&dark);
    let light_palette = GridPalette::from_theme(&light);
    assert_ne!(dark_palette.labels[1], light_palette.labels[1]);
    assert_ne!(dark_palette.labels[2], light_palette.labels[2]);
}

// parity: ProblemsUiTests::gridRowsMarkTheirWorstProblem
#[test]
fn grid_rows_mark_their_worst_problem() {
    let markers = vec![
        ProblemMarker {
            line: LineId(1),
            field: EditorField::Text,
            byte_range: None,
            severity: ProblemSeverity::Warning,
            code: Cow::Borrowed("odd"),
            message_ftl: Cow::Borrowed("odd"),
            fallback_text: "Odd".to_owned(),
            fixes: Vec::new(),
        },
        ProblemMarker {
            line: LineId(1),
            field: EditorField::Text,
            byte_range: None,
            severity: ProblemSeverity::Error,
            code: Cow::Borrowed("bad"),
            message_ftl: Cow::Borrowed("bad"),
            fallback_text: "Bad".to_owned(),
            fixes: Vec::new(),
        },
        ProblemMarker {
            line: LineId(2),
            field: EditorField::Text,
            byte_range: None,
            severity: ProblemSeverity::Info,
            code: Cow::Borrowed("hint"),
            message_ftl: Cow::Borrowed("hint"),
            fallback_text: "Maybe".to_owned(),
            fixes: Vec::new(),
        },
    ];
    let snap = ProblemMarkersSnapshot::build(1, 0, markers);
    let row_marks = collect_gutter_row_marks(
        &snap,
        &RowMarksSnapshot::default(),
        [LineId(1), LineId(2), LineId(3)],
    );
    assert_eq!(row_marks[&LineId(1)][0].colour, MarkColour::Danger);
    assert_eq!(
        row_marks[&LineId(1)][0].note,
        "2 problem(s): 1 error(s), 1 warning(s)"
    );
    assert_eq!(row_marks[&LineId(2)][0].colour, MarkColour::Muted);
    assert_eq!(row_marks[&LineId(2)][0].note, "1 problem(s): 1 hint(s)");
    assert!(!row_marks.contains_key(&LineId(3)));
}

// parity: SpellingUiTests::gridMarksRole
#[test]
fn spelling_ui_grid_marks_role() {
    struct FakeSpellChecker {
        calls: Arc<AtomicUsize>,
    }
    impl SpellChecker for FakeSpellChecker {
        fn ready(&self) -> bool {
            true
        }
        fn generation(&self) -> u64 {
            1
        }
        fn check_word(&self, word: &str) -> bool {
            word != "wrold"
        }
        fn check_text_into(
            &self,
            text: &str,
            _format: SubtitleFormat,
            _check_spelling: bool,
            _wait: bool,
            out: &mut Vec<SpellMark>,
        ) -> SpellCheckStatus {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if let Some(pos) = text.find('}') {
                out.push(SpellMark {
                    range: pos..(pos + 1),
                    kind: SpellMarkKind::BracketError,
                });
            }
            if let Some(pos) = text.find("wrold") {
                out.push(SpellMark {
                    range: pos..(pos + 5),
                    kind: SpellMarkKind::Misspelled,
                });
            }
            SpellCheckStatus::Ready
        }
        fn suggestions(&self, _word: &str, _neighbours: &[&str], _max: usize) -> Vec<String> {
            Vec::new()
        }
        fn add_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
            false
        }
        fn remove_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
            false
        }
        fn available_languages(&self) -> Vec<String> {
            Vec::new()
        }
        fn active_language(&self) -> Option<String> {
            None
        }
        fn set_language(&self, _lang: &str) -> Result<(), hikari_seams::ServiceError> {
            Ok(())
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let mut model = LineTableModel::new();
    model.set_spelling(spell_marks_adapter(Arc::new(FakeSpellChecker {
        calls: Arc::clone(&calls),
    })));
    model.set_document(
        &load_doc(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold}\n\
             Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,wrold\n",
        ),
        None,
    );
    assert_eq!(model.spell_marks_at(0), vec![(11, 11), (6, 10)]);
    assert!(model.spell_marks_at(1).is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    model.set_document(
        &load_doc(
            "[Script Info]\nTLMode: Yes\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold}\n",
        ),
        None,
    );
    assert!(model.spell_marks_at(0).is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

// parity: LineGridTest::paintsOnlyVisibleRowsOfALargeModel
#[test]
fn paints_only_visible_rows_of_a_large_model() {
    hikari_test_support::run_headless(|session| async move {
        let grid = session.update(|cx| {
            install_shell_globals(cx);
            let grid = cx.new(GridView::new);
            grid.update(cx, |g, cx| {
                g.set_size(800.0, 400.0);
                g.set_document(generate_doc(50_000), None, cx);
            });
            grid
        });
        let win = session
            .open_window(hikari_test_support::viewport(800, 400), {
                let grid = grid.clone();
                move |_, _| grid
            })
            .await?;
        let _ = session.capture_frame(win)?;
        let (painted_top, expected_top) = session.update(|cx| {
            let g = grid.read(cx);
            let exp = g
                .geometry()
                .visible_row_count(0.0, g.viewport_height(), 50_000);
            (g.last_painted_row_count(), exp)
        });
        assert!(expected_top > 0 && expected_top < 40);
        assert_eq!(painted_top, expected_top);

        session.update(|cx| {
            grid.update(cx, |g, cx| {
                g.set_content_y(250_000.0);
                cx.notify();
            });
        });
        let _ = session.capture_frame(win)?;
        let (painted_mid, expected_mid, row_at_top) = session.update(|cx| {
            let g = grid.read(cx);
            let exp = g
                .geometry()
                .visible_row_count(g.content_y(), g.viewport_height(), 50_000);
            (
                g.last_painted_row_count(),
                exp,
                g.row_at(g.geometry().header_height + 1.0),
            )
        });
        assert_eq!(painted_mid, expected_mid);
        assert!(row_at_top.is_some());
        Ok(())
    })
    .expect("paints only visible rows");
}

// parity: LineGridTest::scrollingClampsToContent
// parity: LineGridTest::shrinkingKeepsTheActiveLineInView
// parity: LineGridTest::scrollBarsShowOnlyWhenTheRowsOrColumnsDoNotFit
// parity: LineGridTest::arrowKeysScrollTheCurrentColumnIntoView
// parity: LineGridTest::dividersResizeTheColumnOnTheirLeft
// parity: LineGridTest::textGivesUpNoRoomToTheTranslationColumn
// parity: LineGridTest::doubleClickingADividerFitsTheColumnToItsContent
// parity: LineGridTest::savedColumnWidthsComeBack
// parity: LineGridTest::wheelScrollsTheGrid
// parity: LineGridTest::pressesReportTheEndColumnAndDoubleClicks
// parity: LineGridTest::abbreviatedHeadingsNameTheirColumnOnHover
// parity: LineGridTest::showsQcNotesOnTheNumber
// parity: LineGridTest::showsPluginRowMarksInTheNumberGutter
// parity: LineGridTest::followsModelChanges
#[test]
fn grid_layout_scrolling_columns_hover_and_events_parity() {
    gpui_platform::headless().run(|cx| {
        install_shell_globals(cx);
        let grid = cx.new(GridView::new);
        grid.update(cx, |g, cx| {
            g.set_scrollbar_mode(ScrollbarMode::Standard, cx);
            g.set_size(1600.0, 300.0);
            g.set_document(generate_doc(100), None, cx);
            g.set_content_y(-50.0);
            assert_eq!(g.content_y(), 0.0);
            g.set_content_y(1e9);
            assert!((g.content_y() - (g.content_height() - 300.0)).abs() < 0.01);
            assert_eq!(g.row_at(299.0), Some(99));
        });

        grid.update(cx, |g, cx| {
            g.set_document(generate_doc(40), None, cx);
            let rh = g.row_height();
            let hh = g.geometry().header_height;
            g.set_size(1600.0, hh + 41.0 * rh);
            g.set_selection(Selection::single(LineId(34)), Some(LineId(34)), cx);
            assert_eq!(g.current_row(), Some(33));
            assert_eq!(g.content_y(), 0.0);
            g.set_size(1600.0, hh + 7.0 * rh);
            assert!(g.row_at(hh + 1.0).unwrap() <= 33);
            assert_eq!(g.row_at(hh + 7.0 * rh - 1.0), Some(33));
            g.set_size(1600.0, hh + 41.0 * rh);
            g.set_content_y(0.0);
            g.set_size(1600.0, hh + 20.0 * rh);
            g.set_content_y(0.0);
            g.set_size(1600.0, hh + 7.0 * rh);
            assert_eq!(g.content_y(), 0.0);
        });

        grid.update(cx, |g, cx| {
            g.set_size(1600.0, 300.0);
            g.set_document(generate_doc(3), None, cx);
            assert!(!g.vertical_scrollbar_shown());
            assert!(!g.horizontal_scrollbar_shown());
            assert_eq!(g.viewport_width(), 1600.0);
            assert_eq!(g.viewport_height(), 300.0);
            assert_eq!(g.content_width(), 1600.0);

            g.set_document(generate_doc(200), None, cx);
            assert!(g.vertical_scrollbar_shown());
            assert!(!g.horizontal_scrollbar_shown());
            assert_eq!(g.viewport_width(), 1600.0 - SCROLLBAR_ROOM);

            g.set_size(400.0, 300.0);
            assert!(g.vertical_scrollbar_shown());
            assert!(g.horizontal_scrollbar_shown());
            assert_eq!(g.viewport_width(), 400.0 - SCROLLBAR_ROOM);
            assert_eq!(g.viewport_height(), 300.0 - SCROLLBAR_ROOM);
            let text_col = g.text_column().unwrap();
            assert_eq!(f32::from(g.cell_rect(0, text_col).size.width), 120.0);

            g.set_content_x(0.0);
            for _ in 0..g.column_count() {
                g.move_column(1, cx);
            }
            assert!(g.content_x() > 0.0);
        });

        let saved = grid.update(cx, |g, cx| {
            g.set_size(1200.0, 300.0);
            g.set_document(generate_doc(5), None, cx);
            let before = f32::from(g.cell_rect(0, 2).size.width);
            assert!(g.drag_divider(2, 40.0, cx));
            let after = f32::from(g.cell_rect(0, 2).size.width);
            assert!((after - (before + 40.0)).abs() < 0.5);
            assert!(g.double_click_divider(2, cx).is_some());
            g.layout.saved_widths().clone()
        });
        let grid2 = cx.new(GridView::new);
        grid2.update(cx, |g, cx| {
            g.layout.load_saved_widths(saved.clone());
            g.set_size(1200.0, 300.0);
            g.set_document(generate_doc(5), None, cx);
            assert_eq!(g.layout.saved_widths(), &saved);
        });

        grid.update(cx, |g, cx| {
            g.set_size(1200.0, 300.0);
            g.model.set_show_original(true);
            g.set_document(
                load_doc(
                    "[Script Info]\nTLMode: Yes\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,hello\n",
                ),
                None,
                cx,
            );
            let ti = g.layout.index_of(GridColumn::Text).unwrap();
            let tri = g.layout.index_of(GridColumn::Translation).unwrap();
            assert!(
                f32::from(g.cell_rect(0, ti).size.width)
                    >= f32::from(g.cell_rect(0, tri).size.width)
            );
            g.model.set_show_original(false);
        });

        let clicks = Arc::new(std::sync::Mutex::new(Vec::<GridClickEvent>::new()));
        let clicks_cb = Arc::clone(&clicks);
        let _sub = cx.subscribe(&grid, move |_, ev: &GridClickEvent, _| {
            clicks_cb.lock().unwrap().push(*ev);
        });
        grid.update(cx, |g, cx| {
            g.set_size(1000.0, 300.0);
            g.set_document(generate_doc(50), None, cx);
            g.wheel_scroll(0.0, 66.0, cx);
            assert!(g.content_y() > 0.0);
            g.set_content_y(0.0);

            let end_col = g.layout.index_of(GridColumn::End).unwrap();
            let start_col = g.layout.index_of(GridColumn::Start).unwrap();
            let end_rect = g.cell_rect(1, end_col);
            let start_rect = g.cell_rect(2, start_col);
            g.handle_press_at(
                f32::from(end_rect.center().x),
                f32::from(end_rect.center().y),
                Modifiers::default(),
                false,
                cx,
            );
            g.handle_press_at(
                f32::from(end_rect.center().x),
                f32::from(end_rect.center().y),
                Modifiers {
                    control: true,
                    ..Modifiers::default()
                },
                true,
                cx,
            );
            g.handle_press_at(
                f32::from(start_rect.center().x),
                f32::from(start_rect.center().y),
                Modifiers::default(),
                true,
                cx,
            );
        });
        let recorded = clicks.lock().unwrap().clone();
        assert_eq!(recorded.len(), 3);
        assert!(recorded[0].in_end_column && !recorded[0].double_click);
        assert!(recorded[1].in_end_column && recorded[1].double_click && recorded[1].modifiers.control);
        assert!(!recorded[2].in_end_column && recorded[2].double_click);

        grid.update(cx, |g, cx| {
            g.set_size(1200.0, 300.0);
            g.set_document(generate_doc(3), None, cx);
            let hh_mid = g.geometry().header_height * 0.5;
            let mut tips = HashMap::new();
            for c in 0..g.column_count() {
                let rect = g.layout.header_cell_rect(c);
                let title = g.column_title(c).to_owned();
                let tip = g.update_hover(f32::from(rect.center().x), hh_mid, cx).to_owned();
                tips.insert(title, tip);
            }
            assert_eq!(tips.get("L.").map(String::as_str), Some("Layer"));
            assert_eq!(tips.get("Left").map(String::as_str), Some("Left margin"));
            assert_eq!(tips.get("Right").map(String::as_str), Some("Right margin"));
            assert_eq!(tips.get("Vert.").map(String::as_str), Some("Vertical margin"));
            assert_eq!(
                tips.get("CPS").map(String::as_str),
                Some("Characters per second")
            );
            assert_eq!(tips.get("Wraps").map(String::as_str), Some("Line wraps"));
            for word in ["#", "Start", "End", "Style", "Actor", "Effect", "Text"] {
                assert_eq!(tips.get(word).map(String::as_str), Some(""));
            }
            g.clear_hover(cx);
            assert_eq!(g.hover_tooltip(), "");
        });

        grid.update(cx, |g, cx| {
            g.set_size(1000.0, 300.0);
            g.set_document(generate_doc(3), None, cx);
            let plain_w = f32::from(g.cell_rect(0, 0).size.width);
            let second = g.line_at_row(1).unwrap();
            let notes = vec!["0:00:01 TLC: a".to_owned(), "0:00:01 Timing: b".to_owned()];
            g.model.set_qc_marks([(second, notes.clone())].into(), Some(second));
            g.sync_from_model(cx);
            assert_eq!(f32::from(g.cell_rect(0, 0).size.width), plain_w + 12.0);
            assert!(g.row_state_text(1).contains("QC note"));
            let c1 = g.cell_rect(1, 0).center();
            assert_eq!(
                g.update_hover(f32::from(c1.x), f32::from(c1.y), cx),
                notes.join("\n")
            );
            g.model.set_qc_marks(HashMap::new(), None);
            g.sync_from_model(cx);
            assert_eq!(f32::from(g.cell_rect(0, 0).size.width), plain_w);

            g.model.set_row_marks(
                [(
                    second,
                    vec![
                        RowMark {
                            colour: MarkColour::Warning,
                            note: "Chains: Changed since v1".to_owned(),
                        },
                        RowMark {
                            colour: MarkColour::Danger,
                            note: "Other: Removed".to_owned(),
                        },
                    ],
                )]
                .into(),
            );
            g.sync_from_model(cx);
            assert_eq!(f32::from(g.cell_rect(0, 0).size.width), plain_w + 8.0);
            assert_eq!(
                g.row_state_text(1),
                "marked by Chains: Changed since v1, marked by Other: Removed"
            );
            let c1 = g.cell_rect(1, 0).center();
            assert_eq!(
                g.update_hover(f32::from(c1.x), f32::from(c1.y), cx),
                "Chains: Changed since v1\nOther: Removed"
            );
            g.model.set_row_marks(HashMap::new());
            g.sync_from_model(cx);
            assert_eq!(f32::from(g.cell_rect(0, 0).size.width), plain_w);

            g.clear_document(cx);
            assert_eq!(g.row_count(), 0);
        });

        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

// parity: LineGridTest::savesAReviewFrame
// parity: LineGridTest::paintsComparisonColours
// parity: LineGridTest::paintsSpellingMarksAsAWaveUnderTheWord
// parity: LineGridTest::aLongMisspelledWordPaintsOnlyTheVisibleWave
// parity: LineGridTest::paintsTheThemeRoles
// parity: LineGridTest::tintsAndTicksTheLinesOnTheCurrentFrame
// parity: LineGridTest::paintsCommentRows
// parity: LineGridTest::focusRingOnTheCurrentRow
// parity: LineGridTest::paintsTheChangedLineMark
// parity: LineGridTest::paintsTheUnplacedRunsMark
// parity: LineGridTest::unplacedRunsOfAMissingStyleUseTheFirstStyle
// parity: LineGridTest::paintsTheDraftTriangle
// parity: LineGridTest::draftKeystrokesStayCheapOnALargeDocument
// parity: LineGridTest::paintsHiddenTags
#[test]
fn offscreen_grid_painting_parity_and_draft_performance() {
    hikari_test_support::run_headless(|session| async move {
        let grid = session.update(|cx| {
            install_shell_globals(cx);
            cx.new(GridView::new)
        });
        let win = session
            .open_window(hikari_test_support::viewport(720, 200), {
                let grid = grid.clone();
                move |_, _| grid
            })
            .await?;

        let comp = vec![
            LineComparison {
                differences: false,
                matched_row: Some(0),
                marks: Vec::new(),
            },
            LineComparison {
                differences: true,
                matched_row: Some(1),
                marks: vec![0, 3],
            },
            LineComparison {
                differences: true,
                matched_row: None,
                marks: Vec::new(),
            },
            LineComparison {
                differences: false,
                matched_row: None,
                marks: Vec::new(),
            },
        ];
        session.update(|cx| {
            grid.update(cx, |g, cx| {
                g.model.set_change_state(Box::new(|line| match line.id.0 {
                    2 => 1,
                    3 => 2,
                    _ => 0,
                }));
                g.model.set_spelling(Box::new(|text, _, _| {
                    if text.len() >= 3 {
                        vec![(0, text.len().min(50_000) - 1)]
                    } else {
                        Vec::new()
                    }
                }));
                g.set_document(
                    load_doc(
                        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}plain\n\
                         Comment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,a comment\n\
                         Dialogue: 0,0:00:03.00,0:00:04.00,MissingStyle,,0,0,0,,selected\n\
                         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,active\n",
                    ),
                    Some(&comp),
                    cx,
                );
                g.set_selection(Selection::single(LineId(4)), Some(LineId(4)), cx);
                g.set_lines_on_frame(&[LineId(1)], cx);
                g.set_unplaced_runs([(LineId(3), true)].into(), cx);
                let draft = Line {
                    id: LineId(4),
                    text: b"draft edit".to_vec(),
                    ..Line::default()
                };
                g.set_draft(Some(draft), cx);
                assert_eq!(g.cell_text(0, g.text_column().unwrap()), "{\\an8}plain");
                g.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "\u{2600}", cx);
                assert_eq!(g.cell_text(0, g.text_column().unwrap()), "\u{2600}plain");
            });
        });

        for builtin in BuiltinTheme::ALL {
            session.update(|cx| {
                set_active_theme(
                    builtin.id(),
                    builtin_resolved(builtin, &ThemePicks::default()),
                    cx,
                );
            });
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (720, 200));
            assert_eq!(session.update(|cx| grid.read(cx).last_painted_row_count()), 4);
        }

        let long_word = "q".repeat(50_000);
        session.update(|cx| {
            grid.update(cx, |g, cx| {
                g.set_document(
                    load_doc(&format!(
                        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{long_word}\n"
                    )),
                    None,
                    cx,
                );
            });
        });
        let t_wave = Instant::now();
        let _ = session.capture_frame(win)?;
        assert!(t_wave.elapsed().as_millis() < 2_000);

        session.update(|cx| {
            grid.update(cx, |g, cx| {
                g.set_document(generate_doc(20_000), None, cx);
            });
        });
        let _ = session.capture_frame(win)?;
        let t_draft = Instant::now();
        for step in 0..10 {
            session.update(|cx| {
                grid.update(cx, |g, cx| {
                    let mut draft = g.model.record_at(0).cloned().unwrap();
                    draft.text = format!("typing {step}").into_bytes();
                    g.set_draft(Some(draft), cx);
                });
            });
        }
        assert!(t_draft.elapsed().as_millis() < 250);
        Ok(())
    })
    .expect("offscreen grid painting parity");
}

// parity: PlayingFrameTests::featuresReadThePlayersFrameWhilePlaying
#[test]
fn grid_panel_reads_playing_frame_and_minimap_and_perf_commands() {
    hikari_test_support::run_headless(|session| async move {
        let (panel, ws, media, problems) = session.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            let ws = cx.new(|_| WorkspaceEntity::new());
            let media = cx.new(|_| MediaSessionEntity::new());
            let problems = cx.new(|_| ProblemsEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            cx.set_global(MediaSessionHandle(media.clone()));
            cx.set_global(ProblemsHandle(problems.clone()));
            cx.set_global(ServiceRegistryGlobal::default());

            let panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
            assert_eq!(GridPanelRegistration.descriptor().name.as_ref(), PANEL_GRID);
            (panel, ws, media, problems)
        });

        let win = session
            .open_window(hikari_test_support::viewport(640, 320), {
                let panel = panel.clone();
                move |_, _| panel
            })
            .await?;

        let empty_frame = session.capture_frame(win)?;
        assert_eq!((empty_frame.width, empty_frame.height), (640, 320));

        session.update(|cx| {
            ws.update(cx, |w, cx| {
                w.create_unsaved(generate_doc(500), cx);
            });
            media.update(cx, |m, cx| {
                m.set_video(
                    None,
                    VideoMetadata {
                        width: 1280,
                        height: 720,
                        frame_count: 2000,
                        duration_ms: 80_000,
                        ..Default::default()
                    },
                    Timecodes::cfr(25, 1, 2000),
                    vec![0, 25, 50],
                    cx,
                );
                m.play_ms(0, Instant::now(), cx);
                m.set_current_frame(Some(30), cx);
            });
            problems.update(cx, |p, cx| {
                p.replace_source(
                    "qc",
                    vec![ProblemMarker {
                        line: LineId(2),
                        field: EditorField::Text,
                        byte_range: None,
                        severity: ProblemSeverity::Error,
                        code: Cow::Borrowed("cps"),
                        message_ftl: Cow::Borrowed("cps"),
                        fallback_text: "High CPS".to_owned(),
                        fixes: Vec::new(),
                    }],
                    1,
                    cx,
                );
            });
        });

        let _ = session.capture_frame(win)?;

        session.update(|cx| {
            let grid = panel.read(cx).grid().read(cx);
            assert_eq!(grid.row_count(), 500);
            assert!(grid.model.is_on_frame(1));
            assert!(!grid.model.is_on_frame(0));
            assert!(!grid.model.row_marks_at(1).is_empty());

            assert_eq!(grid.minimap.mode, ScrollbarMode::Minimap);
            assert_eq!(
                grid.minimap.effective_mode(640.0, 320.0),
                ScrollbarMode::Minimap
            );
            assert_eq!(grid.minimap.scrollbar_room(640.0, 320.0), MINIMAP_WIDTH);
            assert_eq!(
                grid.minimap.effective_mode(200.0, 320.0),
                ScrollbarMode::Standard
            );
            assert_eq!(
                grid.minimap.effective_mode(640.0, 90.0),
                ScrollbarMode::Standard
            );
            assert!(!grid.minimap.projection().buckets.is_empty());
        });

        let scroll_res = session.update(|cx| {
            CommandRegistry::dispatch_global("grid.scroll", &json!({"y": 440.0}), None, cx)
        });
        assert_eq!(scroll_res, Ok(json!({"content_y": 440.0})));
        let sel_res = session.update(|cx| {
            CommandRegistry::dispatch_global("grid.select", &json!({"row": 25}), None, cx)
        });
        assert!(sel_res.is_ok());
        Ok(())
    })
    .expect("grid panel integration");
}

// parity: LanguageTest::documentIgnoresTheLanguage
#[test]
fn document_ignores_the_language() {
    let ass_script = "\u{feff}[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
        [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,20.5,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
        [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,1:02:03.04,1:02:04.99,Default,Actor,10,20,30,fx,Original subtitle text\n";

    hikari_test_support::run_headless_no_gpu(move |session| async move {
        let (settings, i18n, panel, doc) = session.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|cx| {
                let mut entity = I18nEntity::bundled();
                entity.bind_settings(&settings, WindowId(0), cx);
                entity
            });
            let panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
            let mut doc = load_doc(ass_script);
            doc.set_hikari_property(b"LastStyleStorage", b"Default".to_vec());
            let doc_for_grid = doc.clone();
            panel.update(cx, |p, cx| {
                p.grid().update(cx, |g, cx| {
                    g.set_document(doc_for_grid, None, cx);
                });
            });
            (settings, i18n, panel, doc)
        });

        let snapshot_cells = |model: &LineTableModel| -> Vec<String> {
            let mut out = Vec::new();
            for row in 0..model.row_count() {
                for col in GridColumn::ALL {
                    out.push(model.display_text(row, col));
                }
            }
            out
        };

        let baseline_cells =
            session.update(|cx| snapshot_cells(&panel.read(cx).grid().read(cx).model));
        let baseline_bytes = encode_ass(doc.parts(), SaveOptions::default());
        assert_eq!(&baseline_bytes[..3], b"\xEF\xBB\xBF");
        let baseline_utf8 = String::from_utf8_lossy(&baseline_bytes);
        assert!(
            baseline_utf8.contains("[Hikari]"),
            "expected [Hikari] section in ASS output: {baseline_utf8}"
        );
        assert!(
            baseline_utf8.contains("Style: Default,Arial,20.5,"),
            "expected decimal point style size in ASS output: {baseline_utf8}"
        );
        assert!(
            baseline_utf8.contains("1:02:03.04,1:02:04.99"),
            "expected ASS timestamps in output: {baseline_utf8}"
        );

        for (tag, expected_lang) in [("pl", "pl"), ("th_TH", "th-TH"), ("ko_KR", "ko-KR")] {
            session.update(|cx| {
                settings.update(cx, |s, cx| {
                    s.set(ids::PROGRAM_LANGUAGE, tag, cx).expect("set language");
                });
            });
            session.update(|cx| {
                assert_eq!(i18n.read(cx).language(), expected_lang);
            });
            for pseudo in [Pseudo::None, Pseudo::RightToLeft] {
                session.update(|cx| {
                    i18n.update(cx, |entity, cx| entity.set_pseudo(pseudo, cx));
                    let cells = snapshot_cells(&panel.read(cx).grid().read(cx).model);
                    assert_eq!(
                        cells, baseline_cells,
                        "grid cells changed under language={tag} pseudo={pseudo:?}"
                    );
                    let encoded = encode_ass(doc.parts(), SaveOptions::default());
                    assert_eq!(
                        encoded, baseline_bytes,
                        "saved ASS bytes changed under language={tag} pseudo={pseudo:?}"
                    );
                });
            }
            session.update(|cx| {
                i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::None, cx));
            });
        }
        Ok(())
    })
    .expect("document ignores language");
}

#[test]
fn grid_headers_and_tooltips_follow_live_language_switch_and_pseudo() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        let (i18n, panel) = session.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            let panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
            (i18n, panel)
        });

        session.update(|cx| {
            assert_eq!(panel.read(cx).title_text().as_ref(), "Grid");
            let grid = panel.read(cx).grid().read(cx);
            assert_eq!(grid.header_text_for(GridColumn::Number), "#");
            assert_eq!(grid.header_text_for(GridColumn::Start), "Start");
            assert_eq!(grid.header_text_for(GridColumn::Text), "Text");
            assert_eq!(grid.header_tooltip_for(GridColumn::Layer), Some("Layer"));
            assert_eq!(
                grid.header_tooltip_for(GridColumn::Cps),
                Some("Characters per second")
            );

            assert!(i18n.update(cx, |entity, cx| entity.set_language("pl", cx)));
        });

        session.update(|cx| {
            let expected_title = i18n.read(cx).get("grid-grid").into_owned();
            assert_eq!(panel.read(cx).title_text().as_ref(), expected_title);
            let grid = panel.read(cx).grid().read(cx);
            assert_eq!(
                grid.header_text_for(GridColumn::Text),
                i18n.read(cx)
                    .get(column_header_ftl(GridColumn::Text, false).expect("text ftl"))
                    .as_ref()
            );
            assert_eq!(
                grid.header_tooltip_for(GridColumn::Cps),
                Some(i18n.read(cx).get("grid-characters-per-second").as_ref())
            );

            assert!(i18n.update(cx, |entity, cx| entity.set_language("en", cx)));
            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
        });

        session.update(|cx| {
            let mut shown: Vec<(String, String)> = vec![(
                "grid.title".to_owned(),
                panel.read(cx).title_text().to_string(),
            )];
            let grid = panel.read(cx).grid().read(cx);
            for col in GridColumn::ALL {
                if column_header_ftl(col, false).is_some() {
                    shown.push((
                        format!("grid.header.{col:?}"),
                        grid.header_text_for(col).to_owned(),
                    ));
                }
                if column_tooltip_ftl(col).is_some() {
                    shown.push((
                        format!("grid.tooltip.{col:?}"),
                        grid.header_tooltip_for(col)
                            .expect("tooltip present")
                            .to_owned(),
                    ));
                }
            }
            assert_pseudo_localized(shown.iter().map(|(s, t)| (s.as_str(), t.as_str())), &[]);
        });

        Ok(())
    })
    .expect("grid i18n headers");
}
