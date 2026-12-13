#![forbid(unsafe_code)]

use gpui::{AppContext as _, TestAppContext};
use hikari_ass::load_ass;
use hikari_document::{Document, SubtitleDocument};
use hikari_grid_core::{GridColumn, GridTagsMode, ReadingLimits};
use hikari_panel_grid::GridView;
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::SettingsEntity;
use hikari_subtitle::LineId;

fn load_doc(ass: &str) -> SubtitleDocument {
    Document::new(load_ass(ass.as_bytes()).document)
}

fn sample_doc() -> SubtitleDocument {
    load_doc(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{\\i1}First line\n\
         Dialogue: 0,0:00:02.00,0:00:04.00,Sign,,0,0,0,,Second line\n",
    )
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
