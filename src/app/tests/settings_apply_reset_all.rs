#![forbid(unsafe_code)]

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div,
};
use hikari_ass::load_ass;
use hikari_document::{Document, Selection};
use hikari_editor::{EditorPanel, bind_ass_input_keys, register_editor_panel};
use hikari_editor_core::TagButtonType;
use hikari_panel_grid::GridPanelView;
use hikari_seams::ServiceRegistry;
use hikari_settings::{Defaults, SettingsStorage as _, WindowId, find_setting, ids};
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, ProblemsEntity, ProblemsHandle,
    ServiceRegistryGlobal, SettingsEntity, SettingsHandle, SharedSessionEntity,
    SharedSessionHandle, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
};

const SAMPLE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,First line
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Second line
";

struct GridEditorHost {
    grid_panel: Entity<GridPanelView>,
    editor: Entity<EditorPanel>,
}

impl Render for GridEditorHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.grid_panel.clone())
            .child(self.editor.clone())
    }
}

fn install_app_globals(cx: &mut App) -> Entity<SettingsEntity> {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);
    cx.set_global(ServiceRegistryGlobal::new(ServiceRegistry::new()));
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings.clone()));
    let i18n = cx.new(|cx| {
        let mut entity = I18nEntity::bundled();
        entity.bind_settings(&settings, WindowId(0), cx);
        entity
    });
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut entity = SharedSessionEntity::new();
        entity.bind_workspace(&workspace, cx);
        entity
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    let focus = cx.new(|_| EditorFocusEntity::new());
    cx.set_global(EditorFocusHandle(focus));
    let problems = cx.new(|_| ProblemsEntity::new());
    cx.set_global(ProblemsHandle(problems));
    let overlay = cx.new(|_| InlineOverlayHost::new());
    cx.set_global(InlineOverlayHandle(overlay));
    settings
}

fn mount_grid_and_editor(
    cx: &mut TestAppContext,
) -> (
    Entity<SettingsEntity>,
    Entity<GridPanelView>,
    Entity<EditorPanel>,
    &mut VisualTestContext,
) {
    let settings = cx.update(|cx| {
        let settings = install_app_globals(cx);
        let doc = Document::new(load_ass(SAMPLE_ASS.as_bytes()).document);
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = ws.update(cx, |w, cx| w.create_unsaved(doc, cx));
        if let Some(session) = ws.read(cx).session_entity(doc_id) {
            let first_id = session
                .read(cx)
                .session()
                .document()
                .lines()
                .next()
                .map(|line| line.id);
            if let Some(first_id) = first_id {
                session.update(cx, |s, cx| {
                    s.set_selection(Selection::single(first_id), cx);
                });
            }
        }
        settings
    });
    cx.run_until_parked();

    let (root, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let grid_panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
        let editor = cx.new(|cx| EditorPanel::new(i18n.clone(), window, cx));
        GridEditorHost { grid_panel, editor }
    });
    let (grid_panel, editor) = vcx.update(|_, cx| {
        let host = root.read(cx);
        (host.grid_panel.clone(), host.editor.clone())
    });
    (settings, grid_panel, editor, vcx)
}

// parity: SettingsApplyTests::resetAllResetsTheGridFilterAndTagButtonsShown
#[gpui::test]
fn reset_all_resets_the_grid_filter_and_tag_buttons_shown(cx: &mut TestAppContext) {
    let (settings, grid_panel, editor, vcx) = mount_grid_and_editor(cx);
    let grid = vcx.update(|_, cx| grid_panel.read(cx).grid().clone());

    vcx.update(|_, cx| {
        grid.update(cx, |g, cx| {
            g.set_ignore_filtering(true, cx);
            g.set_filter_inverted(true, cx);
        });
        editor.update(cx, |e, cx| {
            e.add_tag_button(
                "Bold".to_owned(),
                "\\b1".to_owned(),
                TagButtonType::AtCaret,
                String::new(),
                cx,
            )
            .expect("add bold tag button");
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(grid.read(cx).ignore_filtering());
        assert!(grid.read(cx).filter_inverted());
        assert_eq!(editor.read(cx).tag_buttons().count(), 1);
    });

    vcx.update(|_, cx| {
        settings.update(cx, |s, cx| s.reset_all(cx));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(!grid.read(cx).ignore_filtering());
        assert!(!grid.read(cx).filter_inverted());
        assert_eq!(editor.read(cx).tag_buttons().count(), 0);
    });
}

// parity: SettingsApplyTests::resetAllResetsTheLineEditorViewAndHiddenColumnsShown
#[gpui::test]
fn reset_all_resets_the_line_editor_view_and_hidden_columns_shown(cx: &mut TestAppContext) {
    let (settings, grid_panel, editor, vcx) = mount_grid_and_editor(cx);
    let grid = vcx.update(|_, cx| grid_panel.read(cx).grid().clone());

    vcx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.set_show_tags(false, cx);
            e.set_show_as_it_was(true, cx);
            e.set_show_frames(true, cx);
        });
        grid.update(cx, |g, cx| {
            g.toggle_column(1, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let s = settings.read(cx);
        assert!(s.boolean(ids::EDITOR_HIDE_TAGS, WindowId(0)));
        assert_eq!(s.integer(ids::GRID_HIDE_COLUMNS, WindowId(0)), 1);
    });

    vcx.update(|_, cx| {
        settings.update(cx, |s, cx| s.reset_all(cx));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let e = editor.read(cx);
        assert!(e.show_tags());
        assert!(!e.state().show_as_it_was());
        assert!(!e.show_frames());
        assert_eq!(grid.read(cx).model.hidden_columns(), 0);

        let user = settings.read(cx).hub().user();
        for id in [
            ids::EDITOR_HIDE_TAGS,
            ids::EDITOR_SHOW_AS_IT_WAS,
            ids::EDITOR_TIMES_TO_FRAMES_SWITCH,
            ids::GRID_HIDE_COLUMNS,
        ] {
            let def = find_setting(id).expect("known setting id");
            assert!(
                user.read(def).is_none(),
                "setting `{id}` should be cleared from user storage after reset_all"
            );
        }
    });
}
