use std::borrow::Cow;

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, div,
    px, size,
};
use hikari_dock::{BasePanel, DockPlacement, DockToolbarRoom, Panel, PanelEvent};
use hikari_panel_reference::{
    COMPARE_WITH_REFERENCE_COMMAND_ID, PANEL_REFERENCE, ReferenceAction, ReferenceToolbar,
    TOOLBAR_COMMANDS, ToolbarState, dock_title, file_title, pane_name,
};
use hikari_shell::{
    CommandRegistry, DockPanelEntry, I18nEntity, I18nHandle, MenuItem, PanelDescriptor,
    PanelRegistration, panel_window, register_panel_menu,
};
use serde_json::Value;

use super::panel::{build_reference_panel, handle_action};
use super::{ReferenceState, workspace_entity};

const TITLE_FTL: &str = "reference-reference-3926c12a";
const MIN_BODY: (f32, f32) = (240.0, 66.0);

struct ReferenceDockPanel {
    i18n: Entity<I18nEntity>,
    toolbar: Entity<ReferenceToolbar>,
    view: AnyView,
    focus: FocusHandle,
}

impl EventEmitter<PanelEvent> for ReferenceDockPanel {}

impl Focusable for ReferenceDockPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for ReferenceDockPanel {
    fn panel_name(&self) -> &'static str {
        PANEL_REFERENCE
    }
}

impl Panel for ReferenceDockPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get(TITLE_FTL).into_owned())
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let room = cx
            .try_global::<DockToolbarRoom>()
            .map_or(f32::INFINITY, |room| room.0);
        self.toolbar
            .update(cx, |toolbar, cx| toolbar.fit(room, window, cx))
            .then(|| self.toolbar.clone())
    }
}

impl Render for ReferenceDockPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.view.clone())
    }
}

pub(crate) struct ReferenceRegistration;

impl PanelRegistration for ReferenceRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut descriptor = PanelDescriptor::new(PANEL_REFERENCE, TITLE_FTL);
        descriptor.icon = Some(Cow::Borrowed("reference"));
        descriptor.preferred_placement = DockPlacement::Bottom;
        descriptor.minimum_body_hint = size(px(MIN_BODY.0), px(MIN_BODY.1));
        descriptor
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let (view, focus) = build_reference_panel(i18n, window, cx);
        let toolbar = cx.new(|_| ReferenceToolbar::new(i18n.clone()));
        let host = window.window_handle();
        let action_i18n = i18n.clone();
        cx.subscribe(&toolbar, move |_, action, cx| {
            handle_action(*action, &action_i18n, host, cx);
        })
        .detach();
        let shell_window = panel_window(window, cx);
        cx.global_mut::<ReferenceState>()
            .toolbars
            .insert(shell_window, toolbar.downgrade());
        publish_navigation(cx);
        cx.defer(publish_title);
        let panel = cx.new(|_| ReferenceDockPanel {
            i18n: i18n.clone(),
            toolbar,
            view,
            focus,
        });
        DockPanelEntry::new(meta, panel)
    }
}

fn active_toolbar(cx: &App) -> Option<Entity<ReferenceToolbar>> {
    let window = workspace_entity(cx)?.read(cx).active_window();
    cx.try_global::<ReferenceState>()?
        .toolbars
        .get(&window)?
        .upgrade()
}

pub(super) fn install_menu(cx: &mut App) {
    let registry = cx.global_mut::<CommandRegistry>();
    for (command, action) in TOOLBAR_COMMANDS {
        registry.register_handler(command, move |_, _, cx| {
            if let Some(toolbar) = active_toolbar(cx) {
                toolbar.update(cx, |_, cx| cx.emit(action));
            }
            Ok(Value::Null)
        });
        if let ReferenceAction::SetLinked(linked) = action {
            registry.set_checked(command, move |cx| {
                active_toolbar(cx).is_some_and(|toolbar| toolbar.read(cx).linked() == linked)
            });
        }
    }
    register_panel_menu(cx, PANEL_REFERENCE, |cx| {
        let mut rows = active_toolbar(cx)
            .map(|toolbar| toolbar.read(cx).hidden_buttons(cx))
            .unwrap_or_default();
        if cx
            .global::<CommandRegistry>()
            .has_handler(COMPARE_WITH_REFERENCE_COMMAND_ID)
        {
            let label = cx
                .global::<I18nHandle>()
                .0
                .read(cx)
                .get("reference-compare-with-reference")
                .into_owned();
            rows.push(
                MenuItem::literal(COMPARE_WITH_REFERENCE_COMMAND_ID, label)
                    .icon("compare")
                    .into(),
            );
        }
        rows
    });
}

pub(super) fn publish_navigation(cx: &mut App) {
    let Some(reference) = cx.try_global::<ReferenceState>() else {
        return;
    };
    let toolbars: Vec<_> = reference
        .toolbars
        .values()
        .filter_map(WeakEntity::upgrade)
        .collect();
    let state = ToolbarState::of(&reference.navigation);
    for toolbar in toolbars {
        toolbar.update(cx, |toolbar, cx| toolbar.set_state(state, cx));
    }
}

/// Names the reference file in the dock title and for screen readers.
pub(super) fn publish_title(cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(file) = workspace_entity(cx).and_then(|workspace| {
        let workspace = workspace.read(cx);
        let reference = workspace.reference()?;
        Some(
            file_title(workspace, reference)
                .unwrap_or_else(|| i18n.read(cx).get("documents-untitled").into_owned()),
        )
    }) else {
        return;
    };
    let title = dock_title(&file, i18n.read(cx));
    let name = pane_name(&file, i18n.read(cx));
    for window in crate::panels::windows(cx) {
        if let Some(dock) = crate::panels::dock(window, cx) {
            let (title, name) = (title.clone(), name.clone());
            dock.update(cx, |dock, cx| {
                dock.set_panel_title(PANEL_REFERENCE, title, cx);
                dock.set_pane_name(PANEL_REFERENCE, name, cx);
            });
        }
    }
}
