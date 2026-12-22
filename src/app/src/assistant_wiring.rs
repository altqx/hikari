use gpui::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Context, Entity, EntityId,
    Global, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    WeakEntity, Window, div, px,
};
use gpui_component::Placement;
use hikari_dock::{DockPlacement, DockWorkspace, InsertTarget, find_panel_placement};
use hikari_document::DocumentId;
use hikari_editor::EDITOR_PANEL_NAME;
use hikari_panel_grid::update_grid_original_columns;
use hikari_shell::{
    CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogHost, DialogSpec,
    I18nHandle, PanelRegistrationStore, WorkspaceHandle, active_theme, colour_to_rgba,
};
use hikari_tools_ui::{
    ORIGINAL_PANEL_NAME, SHOW_TIMING_POSTPROCESSOR_COMMAND_ID, TIMING_ASSISTANT_COMMAND_ID,
    TIMING_POSTPROCESSOR_PANEL_NAME, TRANSLATION_MODE_COMMAND_ID, TranslationModeChange,
    TranslationModeHook, open_timing_assistant, translation_mode_on, turn_off_translation_mode_now,
    turn_on_translation_mode,
};
use serde_json::json;

const ORIGINAL_PANEL_HEIGHT_PX: f32 = 140.0;

struct AssistantHosts {
    dock: WeakEntity<DockWorkspace>,
    dialogs: WeakEntity<DialogHost>,
    _original_sync: Entity<OriginalSync>,
}

impl Global for AssistantHosts {}

/// Lets the assistant commands show panels and ask questions in the main window, and keeps the
/// Original panel shown while the active file is in Translation mode.
pub fn bind_assistant_hosts(
    dock: &Entity<DockWorkspace>,
    dialogs: &Entity<DialogHost>,
    window: &mut Window,
    cx: &mut App,
) {
    let main_window = window.window_handle();
    let original_sync = cx.new(|cx| OriginalSync::new(main_window, cx));
    cx.set_global(AssistantHosts {
        dock: dock.downgrade(),
        dialogs: dialogs.downgrade(),
        _original_sync: original_sync,
    });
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
    window: AnyWindowHandle,
    on: bool,
    session: Option<(EntityId, Subscription)>,
    _workspace: Option<Subscription>,
}

impl OriginalSync {
    fn new(window: AnyWindowHandle, cx: &mut Context<Self>) -> Self {
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .map(|h| h.0.clone())
            .map(|ws| cx.observe(&ws, |this, _, cx| this.sync(cx)));
        let mut sync = Self {
            window,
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
            let window = self.window;
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| place_original(on, window, cx));
            });
        }
    }
}

fn dock(cx: &App) -> Option<Entity<DockWorkspace>> {
    cx.try_global::<AssistantHosts>()?.dock.upgrade()
}

fn ensure_built(name: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(dock) = dock(cx) else {
        return false;
    };
    let catalog = dock.read(cx).catalog().clone();
    if catalog.contains(name) {
        return true;
    }
    let (Some(factory), Some(i18n)) = (
        cx.try_global::<PanelRegistrationStore>()
            .and_then(|store| store.get(name).cloned()),
        cx.try_global::<I18nHandle>().map(|h| h.0.clone()),
    ) else {
        return false;
    };
    catalog.insert(factory.build_entry(&i18n, window, cx));
    true
}

fn show_panel(name: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(dock) = dock(cx) else {
        return false;
    };
    ensure_built(name, window, cx)
        && dock.update(cx, |d, cx| d.show_panel(name, window, cx).is_ok())
}

fn add_original_above_editor(window: &mut Window, cx: &mut App) -> bool {
    let Some(dock) = dock(cx) else {
        return false;
    };
    let catalog = dock.read(cx).catalog().clone();
    let (Some(original), Some(editor)) = (
        catalog.get(ORIGINAL_PANEL_NAME),
        catalog.get(EDITOR_PANEL_NAME),
    ) else {
        return false;
    };
    let (original_id, editor_id) = (original.panel_id(cx), editor.panel_id(cx));
    let area = dock.read(cx).dock_area().clone();
    area.update(cx, |area, cx| {
        if area
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(editor_id))
            .is_none()
        {
            return false;
        }
        area.add_panel_view(
            original.panel_view(),
            DockPlacement::Center,
            None,
            window,
            cx,
        );
        let Some(node) = area
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(editor_id))
        else {
            return false;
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
        true
    })
}

fn place_original(on: bool, window: &mut Window, cx: &mut App) {
    let Some(dock) = dock(cx) else {
        return;
    };
    let shown = dock.read(cx).is_panel_shown(ORIGINAL_PANEL_NAME, cx);
    if on && !shown {
        let placed = ensure_built(ORIGINAL_PANEL_NAME, window, cx)
            && dock
                .read(cx)
                .catalog()
                .get(ORIGINAL_PANEL_NAME)
                .is_some_and(|entry| {
                    find_panel_placement(dock.read(cx).dock_area().read(cx), entry.panel_id(cx))
                        .is_some()
                });
        if placed || !add_original_above_editor(window, cx) {
            show_panel(ORIGINAL_PANEL_NAME, window, cx);
        }
    } else if !on && shown {
        dock.update(cx, |d, cx| {
            let _ = d.close_panel(ORIGINAL_PANEL_NAME, window, cx);
        });
    }
}

struct TurnOffBody {
    text: SharedString,
    detail: SharedString,
}

impl Render for TurnOffBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .max_w(px(480.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.text.clone()),
            )
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(self.detail.clone()),
            )
    }
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()
}

fn confirm_turn_off(cx: &mut App) -> bool {
    let Some(dialogs) = cx
        .try_global::<AssistantHosts>()
        .and_then(|h| h.dialogs.upgrade())
    else {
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
    let body = cx.new(|_| TurnOffBody {
        text: text.into(),
        detail: detail.into(),
    });
    let asked_for = active_document(cx);
    let spec = DialogSpec::new("translatorModeOffConfirm", "translation-translation-mode")
        .body(body)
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

/// Registers `GLOBAL_TIMING_ASSISTANT`, `GLOBAL_SHOW_TIMING_POSTPROCESSOR` and the
/// `GLOBAL_TRANSLATION_MODE` toggle, which need the main window's dock and dialog host.
pub fn register_assistant_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(TIMING_ASSISTANT_COMMAND_ID, |_args, window, cx| {
            let window = window.ok_or_else(|| {
                CommandError::WindowRequired(TIMING_ASSISTANT_COMMAND_ID.to_owned())
            })?;
            let shown = show_panel(TIMING_POSTPROCESSOR_PANEL_NAME, window, cx);
            let opened = open_timing_assistant(window, cx);
            Ok(json!({ "panel": TIMING_POSTPROCESSOR_PANEL_NAME, "shown": shown, "opened": opened }))
        });
        reg.register_handler(SHOW_TIMING_POSTPROCESSOR_COMMAND_ID, |_args, window, cx| {
            let window = window.ok_or_else(|| {
                CommandError::WindowRequired(SHOW_TIMING_POSTPROCESSOR_COMMAND_ID.to_owned())
            })?;
            Ok(json!({ "shown": show_panel(TIMING_POSTPROCESSOR_PANEL_NAME, window, cx) }))
        });
        reg.register_handler(TRANSLATION_MODE_COMMAND_ID, |args, _window, cx| {
            let confirmed = args.get("confirmed").and_then(serde_json::Value::as_bool);
            if translation_mode_on(cx) {
                if confirmed == Some(true) {
                    let off = turn_off_translation_mode_now(cx);
                    return Ok(json!({ "on": !off }));
                }
                let asked = confirm_turn_off(cx);
                return Ok(json!({ "on": true, "asked": asked }));
            }
            Ok(json!({ "on": turn_on_translation_mode(cx) }))
        });
    });
}
