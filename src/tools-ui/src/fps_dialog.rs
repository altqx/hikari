use std::collections::BTreeSet;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, px,
};
use hikari_document::{Command, DocumentId};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    ActiveDocumentChanged, I18nHandle, WorkspaceEntity, active_theme, colour_to_rgba,
};
use hikari_subtitle::{DocumentTime, SharedLine};

pub const SET_NEW_FPS_COMMAND_ID: &str = "GLOBAL_CHANGE_FPS";

pub const STANDARD_FPS_CHOICES: &[&str] = &[
    "23.976", "24", "25", "29.97", "30", "48", "50", "59.94", "60",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableComboState {
    pub edit_text: String,
    pub popup_open: bool,
    pub editor_focused: bool,
    pub choices: Vec<String>,
}

impl EditableComboState {
    pub fn new(initial: impl Into<String>, choices: Vec<String>) -> Self {
        Self {
            edit_text: initial.into(),
            popup_open: false,
            editor_focused: false,
            choices,
        }
    }

    pub fn click_arrow(&mut self) {
        self.popup_open = !self.popup_open;
        if self.popup_open {
            self.editor_focused = true;
        }
    }

    pub fn close_popup(&mut self) {
        self.popup_open = false;
        self.editor_focused = true;
    }

    pub fn type_text(&mut self, text: &str) -> bool {
        if !self.editor_focused {
            return false;
        }
        self.edit_text.push_str(text);
        true
    }

    pub fn set_edit_text(&mut self, text: impl Into<String>) {
        self.edit_text = text.into();
    }
}

pub fn parse_positive_fps(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "." {
        return None;
    }
    let normalized = trimmed.replace(',', ".");
    let value: f64 = normalized.parse().ok()?;
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub enum SetNewFpsDialogEvent {
    Applied,
    Closed,
}

/// Interactive L3 GPUI Set New FPS dialog scaling every line's start and end times.
pub struct SetNewFpsDialogView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    visible: bool,
    document_id: Option<DocumentId>,
    pub old_fps: EditableComboState,
    pub new_fps: EditableComboState,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SetNewFpsDialogEvent> for SetNewFpsDialogView {}

impl Focusable for SetNewFpsDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SetNewFpsDialogView {
    pub fn new(workspace: Entity<WorkspaceEntity>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workspace, |this, _, event: &ActiveDocumentChanged, cx| {
            if this.visible && this.document_id != event.current {
                this.visible = false;
                this.document_id = None;
                cx.emit(SetNewFpsDialogEvent::Closed);
                cx.notify();
            }
        });
        let choices: Vec<String> = STANDARD_FPS_CHOICES.iter().map(|&s| s.to_owned()).collect();
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            visible: false,
            document_id: None,
            old_fps: EditableComboState::new("23.976", choices.clone()),
            new_fps: EditableComboState::new("25", choices),
            _subscriptions: vec![sub],
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn open(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(doc_id) = self.workspace.read(cx).active_document() else {
            return false;
        };
        self.old_fps.set_edit_text("23.976");
        self.new_fps.set_edit_text("25");
        self.document_id = Some(doc_id);
        self.visible = true;
        cx.notify();
        true
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.document_id = None;
        cx.emit(SetNewFpsDialogEvent::Closed);
        cx.notify();
    }

    pub fn set_old_fps(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.old_fps.set_edit_text(text);
        cx.notify();
    }

    pub fn set_new_fps(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.new_fps.set_edit_text(text);
        cx.notify();
    }

    pub fn old_fps_valid(&self) -> bool {
        parse_positive_fps(&self.old_fps.edit_text).is_some()
    }

    pub fn new_fps_valid(&self) -> bool {
        parse_positive_fps(&self.new_fps.edit_text).is_some()
    }

    pub fn ok_enabled(&self) -> bool {
        self.old_fps_valid() && self.new_fps_valid()
    }

    pub fn scale_factor(&self) -> Option<f64> {
        let old = parse_positive_fps(&self.old_fps.edit_text)?;
        let new = parse_positive_fps(&self.new_fps.edit_text)?;
        Some(old / new)
    }

    pub fn title(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("conversion-set-new-fps").into_owned())
            .unwrap_or_default()
    }

    pub fn ok_label(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("conversion-change-fps").into_owned())
            .unwrap_or_default()
    }

    pub fn scale_text(&self, cx: &App) -> Option<String> {
        let factor = self.scale_factor()?;
        let formatted = format!("{factor:.3}");
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(formatted));
        cx.try_global::<I18nHandle>().map(|h| {
            h.0.read(cx)
                .format("conversion-every-start-and-end-time", &args)
        })
    }

    pub fn old_fps_problem(&self, cx: &App) -> Option<String> {
        if self.old_fps_valid() {
            return None;
        }
        cx.try_global::<I18nHandle>().map(|h| {
            h.0.read(cx)
                .get("conversion-type-a-frame-rate-such")
                .into_owned()
        })
    }

    pub fn new_fps_problem(&self, cx: &App) -> Option<String> {
        if self.new_fps_valid() {
            return None;
        }
        cx.try_global::<I18nHandle>().map(|h| {
            h.0.read(cx)
                .get("conversion-type-a-frame-rate-such")
                .into_owned()
        })
    }

    pub fn press_return(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.ok_enabled() {
            return false;
        }
        self.apply(cx)
    }

    pub fn press_escape(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(factor) = self.scale_factor() else {
            return false;
        };
        let Some(session_entity) = self.workspace.read(cx).active_session_entity() else {
            return false;
        };
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
                if ids.is_empty() {
                    return true;
                }
                let touches: BTreeSet<_> = ids.iter().copied().collect();
                let selection = session.selection().clone();
                let version = session.next_change_version();
                let mut changed = false;
                let cmd = Command::new(
                    b"Set new FPS".to_vec(),
                    session.revision(),
                    touches,
                    false,
                    |doc| {
                        for &id in &ids {
                            let Some(existing) = doc.line(id) else {
                                return false;
                            };
                            let start_ms = ((existing.start.value.microseconds() as f64 / 1000.0)
                                * factor)
                                .round()
                                .max(0.0) as i64;
                            let end_ms = ((existing.end.value.microseconds() as f64 / 1000.0)
                                * factor)
                                .round()
                                .max(0.0) as i64;
                            let new_start = DocumentTime::from_microseconds(start_ms * 1000);
                            let new_end = DocumentTime::from_microseconds(end_ms * 1000);
                            if new_start != existing.start.value || new_end != existing.end.value {
                                let mut updated = (**existing).clone();
                                updated.start.value = new_start;
                                updated.end.value = new_end;
                                updated.edited = true;
                                updated.change_version = version;
                                doc.replace_line(SharedLine::new(updated));
                                changed = true;
                            }
                        }
                        changed
                    },
                );
                let ran = session.run(cmd);
                if ran.is_ok() {
                    session.set_selection(selection);
                }
                !changed || ran.is_ok()
            })
        });
        if ok {
            self.visible = false;
            self.document_id = None;
            cx.emit(SetNewFpsDialogEvent::Applied);
            cx.notify();
        }
        ok
    }
}

impl Render for SetNewFpsDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let heading = self.title(cx);
        let ok_text = self.ok_label(cx);
        let scale = self.scale_text(cx).unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .w_full()
            .p(px(12.0))
            .gap(px(8.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(div().child(heading))
            .child(div().child(scale))
            .child(div().child(ok_text))
    }
}
