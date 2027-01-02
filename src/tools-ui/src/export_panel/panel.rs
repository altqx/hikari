use std::collections::HashMap;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::DocumentId;
use hikari_settings::WindowId;
use hikari_shell::{
    BackgroundRun, CommandError, EditorFocusEntity, EditorFocusHandle, EmptyStateView, I18nEntity,
    PanelAction, PanelDescriptor, PanelRegistration, RunCard, WorkspaceChanged, WorkspaceHandle,
    request_panel_in, show_panel,
};
use serde_json::Value;

use super::ExportForm;
use super::before_export::text as t;
use crate::dialog_window::workspace_and_settings;
use crate::shift_times_panel::focus_grid;
use crate::timing_postprocessor_panel::settings_window;

pub const EXPORT_PANEL_NAME: &str = "Export";
const TITLE: &str = "export-export-as";
const RUN_CARD_PLACE: u32 = 20;

/// What to export from each open document, and the exports that run, also of documents closed since.
#[derive(Default)]
struct ExportForms {
    open: HashMap<DocumentId, Entity<ExportForm>>,
    running: Vec<Entity<ExportForm>>,
}

impl Global for ExportForms {}

fn form_of(document: DocumentId, cx: &mut App) -> Option<Entity<ExportForm>> {
    let known = cx.try_global::<ExportForms>();
    if let Some(form) = known.and_then(|forms| forms.open.get(&document)) {
        return Some(form.clone());
    }
    let (workspace, settings) = workspace_and_settings(cx).ok()?;
    workspace.read(cx).session_entity(document)?;
    let editor_focus = cx
        .try_global::<EditorFocusHandle>()
        .map(|handle| handle.0.clone())
        .unwrap_or_else(|| cx.new(|_| EditorFocusEntity::new()));
    let form = cx.new(|cx| ExportForm::new(document, workspace, settings, editor_focus, cx));
    let forms = cx.default_global::<ExportForms>();
    forms.open.insert(document, form.clone());
    Some(form)
}

pub(super) fn move_form(from: DocumentId, to: DocumentId, cx: &mut App) {
    let forms = cx.default_global::<ExportForms>();
    if let Some(form) = forms.open.remove(&from) {
        forms.open.insert(to, form);
    }
}

pub(super) fn remember_run(form: &Entity<ExportForm>, cx: &mut App) {
    let running = &mut cx.default_global::<ExportForms>().running;
    running.push(form.clone());
}

pub(super) fn forget_run(form: &Entity<ExportForm>, cx: &mut App) {
    let running = &mut cx.default_global::<ExportForms>().running;
    running.retain(|known| known != form);
}

/// Shows `document`'s tab with its export.
pub(super) fn show_export_of(document: DocumentId, cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(window) = workspace.read(cx).window_of(document) else {
        return;
    };
    workspace.update(cx, |workspace, cx| workspace.set_active(document, cx));
    request_panel_in(window, EXPORT_PANEL_NAME, PanelAction::Show, cx);
}

struct ExportRunCard(Entity<RunCard>);

impl Global for ExportRunCard {}

fn unseen_run(cx: &App) -> Option<Entity<ExportForm>> {
    let mut running = cx.try_global::<ExportForms>()?.running.iter();
    running.find(|form| !form.read(cx).is_seen(cx)).cloned()
}

fn stop_unseen_run(cx: &mut App) {
    if let Some(form) = unseen_run(cx) {
        form.update(cx, |form, cx| form.stop_export(cx));
    }
}

fn open_unseen_run(_: &mut Window, cx: &mut App) {
    if let Some(form) = unseen_run(cx) {
        show_export_of(form.read(cx).document_id, cx);
    }
}

pub(super) fn refresh_run_card(cx: &mut App) {
    let run = unseen_run(cx).map(|form| {
        let form = form.read(cx);
        let (doing, progress) = form.run_progress(cx);
        BackgroundRun {
            title: t("export-exporting", cx),
            doing: doing.into(),
            progress,
            can_stop: form.plugin_format.is_none(),
        }
    });
    let pinned = cx.try_global::<ExportRunCard>().map(|card| card.0.clone());
    let card = match pinned {
        Some(card) => card,
        None if run.is_none() => return,
        None => {
            let card = RunCard::pin(
                RUN_CARD_PLACE,
                "exportRunCard",
                "export",
                stop_unseen_run,
                open_unseen_run,
                cx,
            );
            cx.set_global(ExportRunCard(card.clone()));
            card
        }
    };
    card.update(cx, |card, cx| card.show(run, cx));
}

/// Shows the active window's Export as panel, for its active document.
pub fn open_export_panel(cx: &mut App) -> Result<(), CommandError> {
    if show_panel(EXPORT_PANEL_NAME, cx) {
        Ok(())
    } else {
        Err(CommandError::Execution(
            "the Export as panel is not here".into(),
        ))
    }
}

/// The Export as panel: it shows the active document's [`ExportForm`].
pub struct ExportPanel {
    shell: WindowId,
    focus: FocusHandle,
    form: Option<Entity<ExportForm>>,
    _workspace: Option<Subscription>,
}

impl ExportPanel {
    pub fn new(shell: WindowId, cx: &mut Context<Self>) -> Self {
        let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone());
        let workspace = workspace.map(|workspace| cx.observe(&workspace, |_, _, cx| cx.notify()));
        Self {
            shell,
            focus: cx.focus_handle(),
            form: None,
            _workspace: workspace,
        }
    }

    pub fn form(&self) -> Option<&Entity<ExportForm>> {
        self.form.as_ref()
    }

    fn follow_active_document(&mut self, cx: &mut Context<Self>) {
        let workspace = cx.try_global::<WorkspaceHandle>();
        let document = workspace.and_then(|h| h.0.read(cx).active_in(self.shell));
        let form = document.and_then(|document| form_of(document, cx));
        if form == self.form {
            return;
        }
        self.hide_form(cx);
        if let Some(form) = &form {
            let focus = self.focus.clone();
            form.update(cx, |form, cx| {
                form.panel_focus = focus;
                form.refresh_steps(cx);
            });
        }
        self.form = form;
    }

    fn hide_form(&self, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| {
                form.shown_in = None;
                cx.notify();
            });
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = &event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "enter" if held.control && !held.shift && !held.alt => {
                if let Some(form) = &self.form {
                    form.update(cx, |form, cx| {
                        if !form.srv3_colours.picking(cx) {
                            form.run_export(cx);
                        }
                    });
                }
            }
            "escape" if !held.modified() => {
                let asked = self.form.as_ref().is_some_and(|form| {
                    form.update(cx, |form, cx| {
                        let asked = form.question.is_some();
                        form.answer_question("cancel", cx);
                        asked
                    })
                });
                if asked {
                    window.focus(&self.focus, cx);
                } else {
                    focus_grid(window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl EventEmitter<PanelEvent> for ExportPanel {}

impl Focusable for ExportPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for ExportPanel {
    fn panel_name(&self) -> &'static str {
        EXPORT_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(EXPORT_PANEL_NAME);
        state.info = PanelInfo::panel(Value::Null);
        state
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        match &self.form {
            Some(form) if active => form.update(cx, |form, cx| form.refresh_steps(cx)),
            _ => self.hide_form(cx),
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.hide_form(cx);
    }
}

impl Panel for ExportPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        t(TITLE, cx)
    }
}

impl Render for ExportPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_active_document(cx);
        let body = match &self.form {
            Some(form) => form.clone().into_any_element(),
            None => EmptyStateView::new(t("grid-no-document-open", cx))
                .with_icon("export")
                .into_any_element(),
        };
        div()
            .id("export")
            .key_context(EXPORT_PANEL_NAME)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(body)
    }
}

pub struct ExportPanelRegistration;

impl PanelRegistration for ExportPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("export".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(280.0), px(240.0)),
            ..PanelDescriptor::new(EXPORT_PANEL_NAME, TITLE)
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let shell = settings_window(window, cx);
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let panel = cx.new(|cx| ExportPanel::new(shell, cx));
        DockPanelEntry::new(meta, panel)
    }
}

impl ExportForm {
    /// Keeps the form with its document: a reloaded file goes on, a closed one is forgotten.
    pub(super) fn on_workspace(&mut self, event: &WorkspaceChanged, cx: &mut Context<Self>) {
        match *event {
            WorkspaceChanged::Replaced { old, new, .. } if old == self.document_id => {
                self.follow_reload(new, cx);
            }
            WorkspaceChanged::Closed(closed) if closed == self.document_id => {
                let forms = cx.default_global::<ExportForms>();
                forms.open.remove(&closed);
            }
            _ => {}
        }
    }
}
