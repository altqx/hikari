use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, ElementId, FocusHandle, IntoElement,
    ParentElement as _, Pixels, Render, Rgba, SharedString, Stateful, Styled as _, WeakEntity,
    Window, accesskit, canvas, div, prelude::*, px,
};
use hikari_ai::thread::WorkflowMode;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, CheckBox, FooterRole, footer_buttons, theme_icon};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, InputRequest, LogSeverity, Modality,
    ShellPreferences, ToastAction, ToastButton, ToastHandle, ToastLevel, active_theme, ask_for,
    colour_to_rgba, command_window, dialog_body, log_notice, open_dialog_window,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled};

use super::AgentPanelView;
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

const DIALOG_WIDTH: f32 = 360.0;
const FULL_ACCESS_DIALOG_ID: &str = "agentFullAccess";
const DELETE_THREAD_DIALOG_ID: &str = "agentDeleteThread";

#[derive(Default)]
pub(super) struct PopupAnchors {
    pub panel: Cell<Bounds<Pixels>>,
    pub composer: Cell<Bounds<Pixels>>,
    pub model: Cell<Bounds<Pixels>>,
    pub mode: Cell<Bounds<Pixels>>,
    pub workflow_mode: Cell<Bounds<Pixels>>,
    pub thread_menu: Cell<Bounds<Pixels>>,
}

pub(super) fn track_bounds(
    anchors: &std::rc::Rc<PopupAnchors>,
    pick: fn(&PopupAnchors) -> &Cell<Bounds<Pixels>>,
) -> impl IntoElement + use<> {
    let anchors = anchors.clone();
    canvas(
        move |bounds, _, _| pick(&anchors).set(bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub(super) fn mode_name_id(mode: &str) -> &'static str {
    match mode {
        "manual" => "agent-manual",
        "full" => "agent-full-access",
        _ => "agent-auto",
    }
}

pub(super) fn workflow_mode_name_id(mode: WorkflowMode) -> &'static str {
    match mode {
        WorkflowMode::Ask => "agent-workflow-ask",
        WorkflowMode::Edit => "agent-workflow-edit",
        WorkflowMode::Plan => "agent-workflow-plan",
        WorkflowMode::Honya => "agent-workflow-honya",
        WorkflowMode::Swarm => "agent-workflow-swarm",
    }
}

pub(super) fn workflow_mode_detail_id(mode: WorkflowMode) -> &'static str {
    match mode {
        WorkflowMode::Ask => "agent-workflow-ask-detail",
        WorkflowMode::Edit => "agent-workflow-edit-detail",
        WorkflowMode::Plan => "agent-workflow-plan-detail",
        WorkflowMode::Honya => "agent-workflow-honya-detail",
        WorkflowMode::Swarm => "agent-workflow-swarm-detail",
    }
}

pub(super) struct FullAccessDialogView {
    panel: WeakEntity<AgentPanelView>,
    dont_warn: bool,
    committed: bool,
    cancel_focus: FocusHandle,
    dialog: Option<DialogWindowHandle>,
}

impl FullAccessDialogView {
    pub(super) fn set_dont_warn(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.dont_warn = checked;
        cx.notify();
    }

    pub(super) fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        let dont_warn = self.dont_warn;
        let _ = self.panel.update(cx, |panel, cx| {
            panel.apply_full_access(dont_warn, cx);
        });
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.accept(cx));
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }
}

impl Render for FullAccessDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let dont_ask = CheckBox::new(
            "agentFullAccessDontWarn",
            tr_cx(cx, "agent-don-t-warn-me-again"),
        )
        .checked(self.dont_warn)
        .on_toggle(cx.processor(|this, checked: bool, _, cx| {
            this.set_dont_warn(checked, cx);
        }));
        let body = div()
            .id("agentFullAccessQuestion")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(colour_to_rgba(roles.text()))
            .child(tr_cx(cx, "agent-the-agent-changes-subtitles-styles"))
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "agent-these-still-ask-in-every")),
            )
            .child(dont_ask);
        dialog_body(DIALOG_WIDTH, body)
    }
}

impl DialogContent for FullAccessDialogView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cancel = Button::new("agentFullAccessCancel", tr_cx(cx, "agent-cancel"))
            .track_focus(&self.cancel_focus)
            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .into_any_element();
        let confirm = Button::new(
            "agentFullAccessConfirm",
            tr_cx(cx, "agent-turn-on-full-access-119ee9f7"),
        )
        .primary()
        .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
        .into_any_element();
        footer_buttons(vec![
            (FooterRole::Reject, cancel),
            (FooterRole::Accept, confirm),
        ])
    }
}

pub(super) struct DeleteThreadDialogView {
    panel: WeakEntity<AgentPanelView>,
    thread_id: String,
    title: String,
    committed: bool,
    cancel_focus: FocusHandle,
    dialog: Option<DialogWindowHandle>,
}

impl DeleteThreadDialogView {
    pub(super) fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        let id = self.thread_id.clone();
        let _ = self.panel.update(cx, |panel, cx| {
            panel.apply_delete_thread(&id, cx);
        });
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.accept(cx));
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }
}

impl Render for DeleteThreadDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let mut args = FluentArgs::new();
        args.set("arg1", self.title.as_str());
        let body = div()
            .id("agentDeleteQuestion")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(colour_to_rgba(roles.text()))
            .child(tr_fmt_cx(cx, "agent-delete-46175a0d", &args))
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "agent-its-messages-are-deleted-changes")),
            );
        dialog_body(DIALOG_WIDTH, body)
    }
}

impl DialogContent for DeleteThreadDialogView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let delete = Button::new("agentDeleteConfirm", tr_cx(cx, "agent-delete-12243ae1"))
            .danger()
            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
            .into_any_element();
        let cancel = Button::new("agentDeleteCancel", tr_cx(cx, "agent-cancel"))
            .primary()
            .track_focus(&self.cancel_focus)
            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .into_any_element();
        footer_buttons(vec![
            (FooterRole::Destructive, delete),
            (FooterRole::Reject, cancel),
        ])
    }
}

fn shows_notices(cx: &App) -> bool {
    let toasts = cx.try_global::<ToastHandle>();
    let preferences = cx.try_global::<ShellPreferences>();
    toasts.is_some_and(|toasts| toasts.0.read(cx).is_enabled())
        && preferences.is_none_or(|preferences| preferences.toasts_enabled)
}

impl AgentPanelView {
    pub(super) fn open_full_access_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, handle)) = &self.full_access_dialog
            && handle.is_open(cx)
        {
            handle.raise(cx);
            return;
        }
        self.full_access_dialog = None;

        let panel = cx.entity().downgrade();
        let view = cx.new(|cx| FullAccessDialogView {
            panel: panel.clone(),
            dont_warn: false,
            committed: false,
            cancel_focus: cx.focus_handle().tab_stop(true),
            dialog: None,
        });
        let mut spec =
            DialogWindowSpec::titled(FULL_ACCESS_DIALOG_ID, "agent-turn-on-full-access-43e813e4");
        spec.modality = Modality::Window;
        spec.default_button = Some(view.read(cx).cancel_focus.clone());
        let enter_view = view.downgrade();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            let _ = enter_view.update(cx, |this, cx| this.cancel(cx));
        }));
        let on_done = |panel: WeakEntity<AgentPanelView>,
                       view: WeakEntity<FullAccessDialogView>| {
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = panel.update(cx, |this, cx| {
                    if this
                        .full_access_dialog
                        .as_ref()
                        .is_some_and(|(v, _)| Some(v) == view.upgrade().as_ref())
                    {
                        this.full_access_dialog = None;
                        this.composer_view
                            .update(cx, |composer, cx| composer.notify_changed(cx));
                        this.focus_composer(window, cx);
                        cx.notify();
                    }
                });
            })
        };
        spec.on_accept = Some(on_done(panel.clone(), view.downgrade()));
        spec.on_reject = Some(on_done(panel, view.downgrade()));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |this, _| this.dialog = Some(handle.clone()));
            self.full_access_dialog = Some((view, handle));
        }
        cx.notify();
    }

    pub(super) fn delete_thread(
        &mut self,
        id: &str,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let can_undo = shows_notices(cx) && self.controller.can_restore_after_removal(id);
        if !can_undo {
            self.open_delete_thread_dialog(id, title, window, cx);
            return;
        }
        let Some(removed) = self.apply_delete_thread(id, cx) else {
            return;
        };
        let (controller, panel) = (self.controller.clone(), cx.entity().downgrade());
        let removed = Mutex::new(Some(removed));
        let undo: ToastAction = Arc::new(move |cx: &mut App| {
            let Some(removed) = removed.lock().ok().and_then(|mut held| held.take()) else {
                return;
            };
            if !controller.restore(removed) {
                let title = tr_cx(cx, "agent-delete-thread-6dda65d4");
                let text = tr_cx(cx, "agent-thread-not-put-back");
                log_notice(cx, LogSeverity::Warning, title, text);
            }
            let _ = panel.update(cx, |panel, cx| panel.sync_threads(cx));
        });
        let title = tr_cx(cx, "agent-delete-thread-6dda65d4");
        let text = tr_cx(cx, "agent-thread-deleted");
        let undo = ToastButton::new("main-window-undo-from-notice", Some(undo));
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            toasts.update(cx, |host, cx| {
                host.push_notice_with_actions(ToastLevel::Success, title, text, vec![undo], cx);
            });
        }
        self.focus_panel(window, cx);
    }

    pub(super) fn open_delete_thread_dialog(
        &mut self,
        id: &str,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((existing, handle)) = self.delete_thread_dialog.take()
            && handle.is_open(cx)
        {
            if existing.read(cx).thread_id == id {
                handle.raise(cx);
                self.delete_thread_dialog = Some((existing, handle));
                return;
            }
            handle.reject(cx);
        }

        let panel = cx.entity().downgrade();
        let view = cx.new(|cx| DeleteThreadDialogView {
            panel: panel.clone(),
            thread_id: id.to_owned(),
            title: title.to_owned(),
            committed: false,
            cancel_focus: cx.focus_handle().tab_stop(true),
            dialog: None,
        });
        let mut spec =
            DialogWindowSpec::titled(DELETE_THREAD_DIALOG_ID, "agent-delete-thread-6dda65d4");
        spec.modality = Modality::Window;
        spec.default_button = Some(view.read(cx).cancel_focus.clone());
        let enter_view = view.downgrade();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            let _ = enter_view.update(cx, |this, cx| this.cancel(cx));
        }));
        let on_done = |panel: WeakEntity<AgentPanelView>,
                       view: WeakEntity<DeleteThreadDialogView>| {
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = panel.update(cx, |this, cx| {
                    if this
                        .delete_thread_dialog
                        .as_ref()
                        .is_some_and(|(v, _)| Some(v) == view.upgrade().as_ref())
                    {
                        this.delete_thread_dialog = None;
                        this.focus_panel(window, cx);
                        cx.notify();
                    }
                });
            })
        };
        spec.on_accept = Some(on_done(panel.clone(), view.downgrade()));
        spec.on_reject = Some(on_done(panel, view.downgrade()));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |this, _| this.dialog = Some(handle.clone()));
            self.delete_thread_dialog = Some((view, handle));
        }
        cx.notify();
    }

    pub(super) fn rename_thread(
        &mut self,
        thread_id: &str,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_list = self.is_threads_list_open()
            && self.thread_rail.update(cx, |rail, cx| {
                rail.begin_rename(thread_id, current_title, window, cx)
            });
        if in_list {
            return;
        }
        let request = InputRequest {
            asker: "agentRenameThread",
            title: tr_cx(cx, "agent-rename-thread-08e33439").to_string(),
            prompt: tr_cx(cx, "agent-thread-name").to_string(),
            value: current_title.to_owned(),
            ..InputRequest::default()
        };
        let id = thread_id.to_owned();
        ask_for_name(
            request,
            move |panel, name, cx| panel.apply_rename_thread(&id, name, cx),
            window,
            cx,
        );
    }

    pub(super) fn ask_for_group(
        &mut self,
        thread_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = InputRequest {
            asker: "agentCreateGroup",
            title: tr_cx(cx, "agent-create-group").to_string(),
            prompt: tr_cx(cx, "agent-group-name").to_string(),
            ..InputRequest::default()
        };
        let id = thread_id.to_owned();
        ask_for_name(
            request,
            move |panel, name, cx| panel.apply_create_group(&id, name, cx),
            window,
            cx,
        );
    }
}

fn ask_for_name(
    request: InputRequest,
    named: impl FnOnce(&mut AgentPanelView, &str, &mut Context<AgentPanelView>) + 'static,
    window: &Window,
    cx: &mut Context<AgentPanelView>,
) {
    let request = InputRequest {
        check: Some(Rc::new(|name, cx| {
            let is_empty = name.trim().is_empty();
            is_empty.then(|| tr_cx(cx, "explorer-type-a-name").to_string())
        })),
        window: command_window(Some(window), cx),
        ..request
    };
    let panel = cx.weak_entity();
    let done = move |name: Option<String>, cx: &mut App| {
        if let Some(name) = name {
            let _ = panel.update(cx, |panel, cx| named(panel, name.trim(), cx));
        }
    };
    ask_for(request, done, cx);
}

pub(super) fn chooser_button(
    id: &'static str,
    label: SharedString,
    ink: Rgba,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let hover = colour_to_rgba(roles.hover());
    let pressed = colour_to_rgba(roles.pressed());
    let focus = colour_to_rgba(roles.focus());
    flow_row(cx)
        .id(id)
        .role(accesskit::Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(focus))
        .relative()
        .min_w_0()
        .overflow_hidden()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(5.0))
        .items_center()
        .gap(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(ink)
                .child(label),
        )
        .child(theme_icon("chevron-down", 12.0, true, window, cx))
}

pub(super) fn file_chip(
    id: impl Into<ElementId>,
    name: String,
    note: Option<SharedString>,
    active: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let spoken = match &note {
        Some(note) => {
            let mut args = FluentArgs::new();
            args.set("arg1", name.as_str());
            args.set("arg2", note.to_string());
            tr_fmt_cx(cx, "agent-text-d7a57088", &args)
        }
        None => SharedString::from(name.clone()),
    };
    flow_row(cx)
        .id(id)
        .role(accesskit::Role::Group)
        .aria_label(spoken)
        .flex_none()
        .max_w(px(280.0))
        .min_w_0()
        .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
        .px(px(6.0))
        .items_center()
        .gap(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(if active {
            roles.accent()
        } else {
            roles.line()
        }))
        .type_role(TypeRole::SMALL, cx)
        .child(theme_icon("file-subtitles", 14.0, true, window, cx))
        .child(
            div()
                .id("fileChipName")
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis_middle()
                .whitespace_nowrap()
                .child(SharedString::from(name)),
        )
        .children(note.map(|note| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(colour_to_rgba(roles.muted()))
                .child(note)
        }))
}

pub(super) fn chip_remove_button(name: &str, window: &Window, cx: &App) -> Stateful<Div> {
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    let hover = colour_to_rgba(active_theme(cx).roles.hover());
    div()
        .id("fileChipRemove")
        .role(accesskit::Role::Button)
        .aria_label(tr_fmt_cx(cx, "agent-remove-ae0fcf7c", &args))
        .flex_none()
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(theme_icon("tab-close", 12.0, true, window, cx))
}
