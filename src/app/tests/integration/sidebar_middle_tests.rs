#![forbid(unsafe_code)]

use gpui::{App, AppContext as _, Entity, TestAppContext, VisualTestContext};
use hikari_ass::load_ass;
use hikari_dock::{
    BOTH_SIDEBARS_THRESHOLD, MIDDLE_MIN_WIDTH, SIDEBAR_DEFAULT_WIDTH, SideBarEdge,
    SideBarFrameState,
};
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::EditorPanel;
use hikari_panel_grid::GridView;
use hikari_shell::{I18nHandle, WorkspaceHandle};
use hikari_theme::{BuiltinTheme, ThemePicks};

use crate::editor_interaction::install_app_globals;

const SAMPLE_SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello world
Dialogue: 0,0:00:03.50,0:00:05.50,Default,,0,0,0,,Second subtitle line
";

fn install_app_test_globals(cx: &mut App) {
    install_app_globals(cx);
    hikari_theme::init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
}

#[gpui::test]
fn shipped_middle_keeps_its_grid_and_editor_controls(cx: &mut TestAppContext) {
    cx.update(install_app_test_globals);

    let threshold = BOTH_SIDEBARS_THRESHOLD as i32;
    let cases = [
        ("1920: the tools side bar only", 1920, 1080, false, false),
        (
            "just under the threshold: the tools side bar only",
            threshold - 1,
            1200,
            false,
            false,
        ),
        (
            "at the threshold: both side bars",
            threshold,
            1200,
            false,
            true,
        ),
        ("1920: both side bars hidden", 1920, 1080, true, false),
    ];

    for (label, width, height, hide_both, ai_shown) in cases {
        let mut sidebars = SideBarFrameState::with_defaults(
            &["Agent", "Review"],
            &[
                "Explorer",
                "Search",
                "Timing",
                "Postprocessor",
                "History",
                "Styles",
                "QcNotes",
            ],
            width as f32,
        );
        assert_eq!(sidebars.left.open, ai_shown, "{label}: AI side bar state");
        assert!(sidebars.right.open, "{label}: tools side bar starts open");
        if hide_both {
            sidebars.toggle(SideBarEdge::Right, true);
            assert!(!sidebars.right.open, "{label}: tools side bar hidden");
        }

        let (left_w, middle_w, right_w) = sidebars.resolved_widths(width as f32, MIDDLE_MIN_WIDTH);
        assert!(
            middle_w >= MIDDLE_MIN_WIDTH,
            "{label}: middle width {middle_w} must be >= {MIDDLE_MIN_WIDTH} (left {left_w}, right {right_w})"
        );
        if ai_shown {
            assert_eq!(left_w, SIDEBAR_DEFAULT_WIDTH, "{label}: left width");
        } else {
            assert_eq!(left_w, 0.0, "{label}: left hidden width");
        }
        if !hide_both {
            assert_eq!(right_w, SIDEBAR_DEFAULT_WIDTH, "{label}: right width");
        } else {
            assert_eq!(right_w, 0.0, "{label}: right hidden width");
        }

        let (editor, vcx): (Entity<EditorPanel>, &mut VisualTestContext) =
            cx.add_window_view(|window, cx| {
                let i18n = cx.global::<I18nHandle>().0.clone();
                EditorPanel::new(i18n, window, cx)
            });
        let grid = vcx.update(|_, cx| {
            let doc = SubtitleDocument::new(load_ass(SAMPLE_SCRIPT.as_bytes()).document);
            let first_line = doc.lines().next().expect("sample line").id;
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc.clone(), cx));
            let session = workspace
                .read(cx)
                .session_entity(doc_id)
                .expect("active session");
            session.update(cx, |s, cx| {
                s.set_selection(Selection::single(first_line), cx);
            });

            let grid = cx.new(GridView::new);
            grid.update(cx, |g, cx| {
                g.set_size(middle_w, (height as f32 * 0.45).max(240.0));
                g.set_document(doc, None, cx);
            });
            grid
        });
        vcx.run_until_parked();

        vcx.update(|window, cx| {
            assert!(
                editor.read(cx).state().has_line(),
                "{label}: editor has active line"
            );
            let g = grid.read(cx);
            assert!(g.column_count() > 0, "{label}: grid has columns");
            let mut saw_style = false;
            for c in 0..g.column_count() {
                let rect = g.cell_rect(0, c);
                let col_w = f32::from(rect.size.width);
                let title = g.column_title(c);
                assert!(
                    col_w > 0.0,
                    "{label}: column {title} must have positive width"
                );
                if title == "Style" {
                    saw_style = true;
                    assert!(
                        col_w >= 60.0 && col_w <= middle_w / 3.0,
                        "{label}: Style column width {col_w} outside [60, {}]",
                        middle_w / 3.0
                    );
                }
            }
            assert!(saw_style, "{label}: Style column must be visible");
            window.remove_window();
        });
        vcx.run_until_parked();
    }
}
