use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EntityId, Global, SharedString,
    Subscription, Window, px,
};
use gpui_component::Placement;
use hikari_dock::{
    DockArea, DockPanelEntry, DockPlacement, DockWorkspace, InsertTarget, find_panel_placement,
};
use hikari_document::DocumentId;
use hikari_editor::{EDITOR_PANEL_NAME, EditorPanel};
use hikari_panel_grid::update_grid_original_columns;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandRegistry, DialogButton, DialogButtonRole, DialogSpec, I18nHandle, NoticeSeverity,
    WorkspaceHandle, active_shell_window, command_dialog_host,
};
use hikari_tools_ui::{
    ORIGINAL_PANEL_NAME, OriginalTextPanelView, TIMING_ASSISTANT_COMMAND_ID,
    TIMING_POSTPROCESSOR_PANEL_NAME, TRANSLATION_MODE_COMMAND_ID, TranslationModeChange,
    TranslationModeHook, apply_timing_layout_preset, open_timing_assistant, translation_mode_on,
    turn_off_translation_mode_now, turn_on_translation_mode,
};
use serde_json::json;

use crate::layout_modes::{bind_layout_modes, choose_mode_of};
use crate::panels::{PRESET_TIMING, close_unless_in_side_bar, in_shell_window, show_panel};

const ORIGINAL_PANEL_HEIGHT_PX: f32 = 140.0;

struct OriginalSyncHandle {
    _original_sync: Entity<OriginalSync>,
}

impl Global for OriginalSyncHandle {}

/// Keeps the Original panel shown while the active file is in Translation mode.
pub fn bind_original_sync(shell: WindowId, cx: &mut App) {
    bind_layout_modes(shell, cx);
    let original_sync = cx.new(OriginalSync::new);
    cx.set_global(OriginalSyncHandle {
        _original_sync: original_sync,
    });
    arrangement_swapped(shell, cx);
    cx.set_global(TranslationModeHook(|change, cx| {
        update_grid_original_columns(
            |columns, document, show_original| match change {
                TranslationModeChange::TurnedOn => columns.turned_on(document, show_original),
                TranslationModeChange::TurnedOff => columns.turned_off(document),
                TranslationModeChange::Pasted => columns.pasted(document),
            },
            cx,
        );
    }));
}

struct OriginalSync {
    on: bool,
    session: Option<(EntityId, Subscription)>,
    _workspace: Option<Subscription>,
}

impl OriginalSync {
    fn new(cx: &mut Context<Self>) -> Self {
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .map(|h| h.0.clone())
            .map(|ws| cx.observe(&ws, |this, _, cx| this.sync(cx)));
        let mut sync = Self {
            on: false,
            session: None,
            _workspace: workspace,
        };
        sync.sync(cx);
        sync
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let session = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).active_session_entity());
        let id = session.as_ref().map(Entity::entity_id);
        if self.session.as_ref().map(|(watched, _)| *watched) != id {
            self.session =
                session.map(|s| (s.entity_id(), cx.observe(&s, |this, _, cx| this.sync(cx))));
        }
        let on = translation_mode_on(cx);
        if on != self.on {
            self.on = on;
            arrangement_swapped(active_shell_window(cx), cx);
        }
    }
}

fn add_original_above_editor(
    dock: &Entity<DockWorkspace>,
    original: &DockPanelEntry,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(editor) = dock.read(cx).catalog().get(EDITOR_PANEL_NAME) else {
        return;
    };
    let (original_id, editor_id) = (original.panel_id(cx), editor.panel_id(cx));
    let area = dock.read(cx).dock_area().clone();
    area.update(cx, |area, cx| {
        let editor_node = |area: &DockArea| {
            area.layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(editor_id))
        };
        if editor_node(area).is_none() {
            return;
        }
        area.add_panel_view(
            original.panel_view(),
            DockPlacement::Center,
            None,
            window,
            cx,
        );
        let Some(node) = editor_node(area) else {
            return;
        };
        area.move_panel(
            original_id,
            InsertTarget::Split {
                node,
                placement: Placement::Top,
                size: Some(px(ORIGINAL_PANEL_HEIGHT_PX)),
            },
            window,
            cx,
        );
    });
}

pub(crate) fn translation_mode_on_in(window: WindowId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session_in(window))
        .is_some_and(|session| {
            hikari_tools::translation_mode::translation_mode_on(session.read(cx).document())
        })
}

fn place_original(dock: &Entity<DockWorkspace>, on: bool, window: &mut Window, cx: &mut App) {
    let shown = dock.read(cx).is_panel_shown(ORIGINAL_PANEL_NAME, cx);
    if on && !shown {
        let Ok(original) = dock.update(cx, |dock, cx| {
            dock.ensure_entry(ORIGINAL_PANEL_NAME, window, cx)
        }) else {
            return;
        };
        let workspace = dock.read(cx);
        let has_place = workspace
            .sidebars()
            .contains_panel(ORIGINAL_PANEL_NAME)
            .is_some()
            || find_panel_placement(workspace.dock_area().read(cx), original.panel_id(cx))
                .is_some()
            || workspace.remembers_place(ORIGINAL_PANEL_NAME);
        if !has_place {
            add_original_above_editor(dock, &original, window, cx);
        }
        show_panel(dock, ORIGINAL_PANEL_NAME, window, cx);
    } else if !on && shown {
        close_unless_in_side_bar(dock, ORIGINAL_PANEL_NAME, window, cx);
    }
}

/// Puts the Original panel back, or takes it away, after another arrangement replaced the panels.
pub(crate) fn arrangement_swapped(shell: WindowId, cx: &mut App) {
    in_shell_window(shell, cx, move |dock, window, cx| {
        let on = translation_mode_on_in(shell, cx);
        place_original(dock, on, window, cx)
    });
}

pub(crate) fn preset_chosen(preset: &str, shell: WindowId, cx: &mut App) {
    choose_mode_of(preset, shell, cx);
    if preset == PRESET_TIMING {
        apply_timing_layout_preset(shell, cx);
    }
}

/// While `dock` shows its Original panel in Translation mode, its Line editor's original field sits in that panel.
pub(crate) fn follow_original_panel(dock: &Entity<DockWorkspace>, cx: &mut App) {
    host_original_field(dock, cx);
    let area = dock.read(cx).dock_area().clone();
    let floating = dock.read(cx).floating_host().clone();
    let weak = dock.downgrade();
    let again = move |cx: &mut App| {
        if let Some(dock) = weak.upgrade() {
            host_original_field(&dock, cx);
        }
    };
    let (on_area, on_floating, on_editor) = (again.clone(), again.clone(), again);
    cx.observe(dock, |dock, cx| host_original_field(&dock, cx))
        .detach();
    cx.observe(&area, move |_, cx| on_area(cx)).detach();
    cx.observe(&floating, move |_, cx| on_floating(cx)).detach();
    if let Some(editor) = line_editor(dock, cx) {
        cx.observe(&editor, move |_, cx| on_editor(cx)).detach();
    }
}

pub(crate) fn line_editor(dock: &Entity<DockWorkspace>, cx: &App) -> Option<Entity<EditorPanel>> {
    let entry = dock.read(cx).catalog().get(EDITOR_PANEL_NAME)?;
    entry.any_view().downcast().ok()
}

fn original_panel(dock: &Entity<DockWorkspace>, cx: &App) -> Option<Entity<OriginalTextPanelView>> {
    let entry = dock.read(cx).catalog().get(ORIGINAL_PANEL_NAME)?;
    entry.any_view().downcast().ok()
}

fn host_original_field(dock: &Entity<DockWorkspace>, cx: &mut App) {
    let shown = dock.read(cx).is_panel_shown(ORIGINAL_PANEL_NAME, cx);
    let Some(editor) = line_editor(dock, cx) else {
        return;
    };
    let field = editor.update(cx, |editor, cx| {
        editor.set_original_panel_shown(shown, cx);
        editor
            .original_shown()
            .then(|| editor.original_input().clone().into())
    });
    title_line_editor(dock, editor.read(cx).original_shown(), cx);
    if let Some(panel) = original_panel(dock, cx) {
        panel.update(cx, |panel, cx| panel.set_original_input(field, cx));
    }
}

fn title_line_editor(dock: &Entity<DockWorkspace>, original_shown: bool, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title: SharedString = i18n
        .read(cx)
        .get(if original_shown {
            "editor-line-editor-translated"
        } else {
            "editor-line-editor-e316c392"
        })
        .into_owned()
        .into();
    let entry = dock.read(cx).catalog().get(EDITOR_PANEL_NAME);
    if entry.is_some_and(|entry| entry.meta().title != title) {
        dock.update(cx, |dock, cx| {
            dock.set_panel_title(EDITOR_PANEL_NAME, title, cx)
        });
    }
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()
}

fn confirm_turn_off(window: Option<&Window>, cx: &mut App) -> bool {
    let Some(dialogs) = command_dialog_host(window, cx) else {
        return turn_off_translation_mode_now(cx);
    };
    let (text, detail) = cx
        .try_global::<I18nHandle>()
        .map(|h| {
            let i18n = h.0.read(cx);
            (
                i18n.get("translation-turn-off-translation-mode")
                    .into_owned(),
                i18n.get("translation-each-translated-line-keeps-its")
                    .into_owned(),
            )
        })
        .unwrap_or_default();
    let asked_for = active_document(cx);
    let spec = DialogSpec::new("translatorModeOffConfirm", "translation-translation-mode")
        .message(text)
        .detail(detail)
        .severity(NoticeSeverity::Warning)
        .buttons(vec![
            DialogButton {
                id: "keepOn".into(),
                label_ftl: "translation-keep-it-on".into(),
                role: DialogButtonRole::Cancel,
            },
            DialogButton {
                id: "turnOff".into(),
                label_ftl: "translation-turn-off".into(),
                role: DialogButtonRole::Danger,
            },
        ])
        .default_button("keepOn")
        .on_close(move |button, cx| {
            if button == Some("turnOff") && active_document(cx) == asked_for {
                turn_off_translation_mode_now(cx);
            }
        });
    dialogs.update(cx, |host, cx| host.open(spec, cx));
    true
}

/// Registers `GLOBAL_TIMING_ASSISTANT` and the `GLOBAL_TRANSLATION_MODE` toggle, which need the
/// main window's dock.
pub fn register_assistant_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(TIMING_ASSISTANT_COMMAND_ID, |_args, _window, cx| {
            in_shell_window(active_shell_window(cx), cx, |dock, window, cx| {
                show_panel(dock, TIMING_POSTPROCESSOR_PANEL_NAME, window, cx);
                open_timing_assistant(window, cx);
            });
            Ok(json!({ "panel": TIMING_POSTPROCESSOR_PANEL_NAME }))
        });
        reg.register_handler(TRANSLATION_MODE_COMMAND_ID, |args, window, cx| {
            let confirmed = args.get("confirmed").and_then(serde_json::Value::as_bool);
            if translation_mode_on(cx) {
                if confirmed == Some(true) {
                    let off = turn_off_translation_mode_now(cx);
                    return Ok(json!({ "on": !off }));
                }
                let asked = confirm_turn_off(window.as_deref(), cx);
                return Ok(json!({ "on": true, "asked": asked }));
            }
            Ok(json!({ "on": turn_on_translation_mode(cx) }))
        });
    });
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::Document;
    use hikari_plugins_ui::PluginRuntimeGlobal;
    use hikari_tools::translation_mode::turn_on_translation_mode_step;

    use super::*;
    use crate::{ShellWindow, build_service_registry, install_standard_globals, panels};

    #[test]
    fn the_original_field_is_in_one_panel_at_a_time() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let plugin_runtime = PluginRuntimeGlobal::new(None);
                let services = build_service_registry(&plugin_runtime, None);
                install_standard_globals(cx, None, services, plugin_runtime);
                let source =
                    b"[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,Hi\n";
                let document = Document::new(load_ass(source).document);
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx));
            });
            let window = session
                .open_window(hikari_test_support::viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;
            let hosts = |cx: &App| {
                let dock = panels::dock(WindowId(0), cx).expect("the window has a dock");
                let editor = line_editor(&dock, cx).expect("the Line editor");
                let panel = original_panel(&dock, cx).expect("the Original panel");
                let field = editor.read(cx).original_input().entity_id();
                (
                    panel.read(cx).original_input().map(|view| view.entity_id()) == Some(field),
                    editor.read(cx).original_shown(),
                )
            };

            session.update_window(window, |_, window, cx| {
                let dock = panels::dock(WindowId(0), cx).expect("the window has a dock");
                show_panel(&dock, ORIGINAL_PANEL_NAME, window, cx);
            })?;
            session.draw_window(window)?;
            assert_eq!(session.update(|cx| hosts(cx)), (false, false));

            session.update(|cx| {
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                let document = workspace
                    .read(cx)
                    .active_session_entity()
                    .expect("an open file");
                document.update(cx, |document, cx| {
                    document
                        .update_session(cx, turn_on_translation_mode_step)
                        .expect("Translation mode turns on");
                });
            });
            session.draw_window(window)?;
            assert_eq!(session.update(|cx| hosts(cx)), (true, true));
            Ok(())
        })
        .expect("the Original panel shows in a headless window");
    }
}
