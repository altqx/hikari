#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{AppContext as _, Focusable as _, Keystroke, TestAppContext};
use hikari_ass::load_ass;
use hikari_document::{Document, SubtitleDocument};
use hikari_grid_core::{GridColumn, GridTagsMode, ReadingLimits};
use hikari_panel_grid::{GridFilterChanged, GridPanelView, GridView};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    CommandRegistry, HotkeyWindow, I18nEntity, KeymapHandle, SettingsEntity, SettingsHandle,
    WorkspaceEntity, WorkspaceHandle, install_shell_globals,
};
use hikari_subtitle::LineId;

fn load_doc(ass: &str) -> SubtitleDocument {
    Document::new(load_ass(ass.as_bytes()).document)
}

fn tl_mode_doc(extra_script_info: &str) -> SubtitleDocument {
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\n{extra_script_info}\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{{Hola}}Hello\n"
    );
    load_doc(&script)
}

fn sample_doc() -> SubtitleDocument {
    load_doc(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{\\i1}First line\n\
         Dialogue: 0,0:00:02.00,0:00:04.00,Sign,,0,0,0,,Second line\n",
    )
}

// parity: SettingsApplyTests::theGridFilterFollowsAWriteFromOutsideIt
#[gpui::test]
fn the_grid_filter_follows_a_write_from_outside_it(cx: &mut TestAppContext) {
    let changed = Arc::new(AtomicUsize::new(0));
    let changed_sub = Arc::clone(&changed);
    let (settings, grid, _sub) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view
        });
        let sub = cx.subscribe(&grid, move |_, _: &GridFilterChanged, _| {
            changed_sub.fetch_add(1, Ordering::SeqCst);
        });
        (settings, grid, sub)
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::GRID_FILTER_INVERTED, true, cx).unwrap();
            s.set(ids::GRID_ADD_TO_FILTER, true, cx).unwrap();
            s.set(ids::GRID_FILTER_AFTER_LOAD, true, cx).unwrap();
            s.set(ids::GRID_IGNORE_FILTERING, true, cx).unwrap();
            s.set(ids::GRID_FILTER_STYLES, vec!["Sign".to_owned()], cx)
                .unwrap();
            s.set(ids::GRID_FILTER_BY, 1i64, cx).unwrap();
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert!(g.filter_inverted());
        assert!(g.add_to_filter());
        assert!(g.filter_after_load());
        assert!(g.ignore_filtering());
        assert_eq!(g.filter_styles(), &["Sign".to_owned()]);
        assert_eq!(g.filter_by(), 1);
    });
    assert_eq!(changed.load(Ordering::SeqCst), 6);
}

// parity: SettingsApplyTests::theGridFilterFollowsARowReset
#[gpui::test]
fn the_grid_filter_follows_a_row_reset(cx: &mut TestAppContext) {
    let (settings, grid) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view
        });
        (settings, grid)
    });

    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.set_filter_inverted(true, cx);
            g.set_ignore_filtering(true, cx);
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.reset(ids::GRID_FILTER_INVERTED, cx);
            s.reset(ids::GRID_IGNORE_FILTERING, cx);
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert!(!g.filter_inverted());
        assert!(!g.ignore_filtering());
    });
}

// parity: SettingsApplyTests::theGridFilterKeepsItsOwnWriteOfTwoSettings
#[gpui::test]
fn the_grid_filter_keeps_its_own_write_of_two_settings(cx: &mut TestAppContext) {
    let (settings, grid) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view
        });
        (settings, grid)
    });

    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.set_filter_style("Sign", true, cx);
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert_eq!(g.filter_styles(), &["Sign".to_owned()]);
        assert_eq!(g.filter_by(), 1);
        let s = settings.read(cx);
        assert_eq!(s.list(ids::GRID_FILTER_STYLES, WindowId(0)), vec!["Sign"]);
        assert_eq!(s.integer(ids::GRID_FILTER_BY, WindowId(0)), 1);
    });

    cx.update(|cx| {
        grid.update(cx, |g, cx| {
            g.set_filter_style("Sign", false, cx);
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let g = grid.read(cx);
        assert!(g.filter_styles().is_empty());
        assert_eq!(g.filter_by(), 0);
        let s = settings.read(cx);
        assert!(s.list(ids::GRID_FILTER_STYLES, WindowId(0)).is_empty());
        assert_eq!(s.integer(ids::GRID_FILTER_BY, WindowId(0)), 0);
    });
}

// parity: SettingsApplyTests::showTheOriginalAppliesToOpenTranslatorModeFilesAtOnce
#[gpui::test]
fn show_the_original_applies_to_open_translator_mode_files_at_once(cx: &mut TestAppContext) {
    let (settings, plain_grid, forced_grid) = cx.update(|cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let plain_grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.set_i18n(i18n.clone(), cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view.set_document(tl_mode_doc(""), None, cx);
            view
        });
        let forced_grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.set_i18n(i18n.clone(), cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view.set_document(tl_mode_doc("TLMode Showtl: Yes\n"), None, cx);
            view
        });
        (settings, plain_grid, forced_grid)
    });

    let original_shown = |cx: &gpui::App, grid: &gpui::Entity<GridView>| -> bool {
        let g = grid.read(cx);
        g.model.header_text(GridColumn::Text) == "Original text"
            && g.header_text_for(GridColumn::Text) == "Original text"
            && g.model.show_original()
    };

    cx.read(|cx| {
        assert!(!original_shown(cx, &plain_grid));
        assert!(original_shown(cx, &forced_grid));
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::TRANSLATION_SHOW_ORIGINAL, true, cx).unwrap();
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert!(original_shown(cx, &plain_grid));
        assert!(original_shown(cx, &forced_grid));
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::TRANSLATION_SHOW_ORIGINAL, false, cx).unwrap();
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert!(!original_shown(cx, &plain_grid));
        assert!(original_shown(cx, &forced_grid));
    });
}

// parity: ShellTest::ignoreFilteringHotkeyTogglesFromTheOption
#[gpui::test]
fn ignore_filtering_hotkey_toggles_from_the_option(cx: &mut TestAppContext) {
    let (settings, i18n, keymap) = cx.update(|cx| {
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.set_global(SettingsHandle(settings.clone()));
        let keymap = cx.global::<KeymapHandle>().0.clone();
        keymap.update(cx, |km, cx| km.bind_settings(&settings, cx));

        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            w.create_unsaved(sample_doc(), cx);
        });
        cx.set_global(WorkspaceHandle(ws));

        let i18n = cx.new(|_| I18nEntity::bundled());
        (settings, i18n, keymap)
    });

    let (panel, vcx) = cx.add_window_view(|_window, cx| GridPanelView::new(&i18n, cx));
    let grid = vcx.update(|_window, cx| panel.read(cx).grid().clone());

    vcx.update(|_window, cx| {
        settings.update(cx, |s, cx| {
            s.set_hotkey_override(
                HotkeyWindow::Grid.toml_table_name(),
                "GRID_FILTER_IGNORE_IN_ACTIONS",
                "Ctrl-Shift-Y",
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        grid.update(cx, |g, cx| {
            g.set_ignore_filtering(true, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        settings.update(cx, |s, cx| s.reset_all(cx));
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        assert!(
            !settings
                .read(cx)
                .boolean(ids::GRID_IGNORE_FILTERING, WindowId(0))
        );
        assert!(!grid.read(cx).ignore_filtering());
        assert_eq!(
            keymap
                .read(cx)
                .shortcut_for("GRID_FILTER_IGNORE_IN_ACTIONS", Some(HotkeyWindow::Grid)),
            Some("Ctrl-Shift-Y")
        );
        assert!(
            cx.global::<CommandRegistry>()
                .has_handler("GRID_FILTER_IGNORE_IN_ACTIONS")
        );
    });

    vcx.update(|window, cx| {
        let focus = grid.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    let _ = vcx.refresh();
    vcx.run_until_parked();

    let keystroke = Keystroke::parse("ctrl-shift-y").expect("parse ctrl-shift-y");
    vcx.update(|window, cx| {
        window.dispatch_keystroke(keystroke.clone(), cx);
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        assert!(grid.read(cx).ignore_filtering());
        assert!(
            settings
                .read(cx)
                .boolean(ids::GRID_IGNORE_FILTERING, WindowId(0))
        );
    });

    vcx.update(|window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        assert!(!grid.read(cx).ignore_filtering());
        assert!(
            !settings
                .read(cx)
                .boolean(ids::GRID_IGNORE_FILTERING, WindowId(0))
        );
    });
}

#[gpui::test]
fn live_grid_settings_apply_and_reset_all_across_model_and_preferences(cx: &mut TestAppContext) {
    let (settings, grid) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.bind_settings(settings.clone(), WindowId(0), cx);
            view.set_document(sample_doc(), None, cx);
            view.set_lines_on_frame(&[LineId(1)], cx);
            view
        });
        (settings, grid)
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
    });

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
        assert!(g.preferences().mark_current_frame);
        assert!(g.preferences().change_active_on_selection);
        assert!(g.preferences().split_frames_bake_animations);
    });
}
