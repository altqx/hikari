use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, WindowId,
    accesskit, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputState, Textarea, TextareaState};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::thread::WorkflowMode;
use hikari_ai::workflows::{
    BUILTIN_AUDIT_MISSING_FONTS_ID, BUILTIN_CUT_BURN_PREVIEW_ID, BUILTIN_FULL_EPISODE_SWARM_ID,
    BUILTIN_QC_CPS_OVERLAPS_ID, BUILTIN_TYPESET_SIGNS_SCENE_ID, WorkflowScope, WorkflowTemplate,
    slugify_workflow_id,
};
use hikari_shell::controls::{
    Button, FooterRole, ScrollBar, TextField, footer_order, scroll_area, theme_icon,
};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, Modality, ToastHandle, ToastLevel,
    active_theme, colour_to_rgba, open_dialog_window, panel_padding_px,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use super::AgentPanelView;
use super::popups::workflow_mode_name_id;
use crate::direction::flow_row;
use crate::tr_cx;

const WORKFLOW_TOAST_TTL: Duration = Duration::from_secs(4);
const WORKFLOW_DIALOG_ID: &str = "agentWorkflowManager";
const WORKFLOW_DIALOG_DEFAULT_WIDTH: f32 = 540.0;
const WORKFLOW_DIALOG_DEFAULT_BODY_HEIGHT: f32 = 440.0;
const WORKFLOW_DIALOG_MIN_WIDTH: f32 = 460.0;
const WORKFLOW_DIALOG_MIN_HEIGHT: f32 = 400.0;

pub fn builtin_template_title_id(id: &str) -> Option<&'static str> {
    match id {
        BUILTIN_FULL_EPISODE_SWARM_ID => Some("agent-workflow-tpl-full-episode-swarm"),
        BUILTIN_QC_CPS_OVERLAPS_ID => Some("agent-workflow-tpl-qc-cps"),
        BUILTIN_TYPESET_SIGNS_SCENE_ID => Some("agent-workflow-tpl-typeset-signs"),
        BUILTIN_AUDIT_MISSING_FONTS_ID => Some("agent-workflow-tpl-audit-fonts"),
        BUILTIN_CUT_BURN_PREVIEW_ID => Some("agent-workflow-tpl-preview-clip"),
        _ => None,
    }
}

pub fn builtin_template_detail_id(id: &str) -> Option<&'static str> {
    match id {
        BUILTIN_FULL_EPISODE_SWARM_ID => Some("agent-workflow-tpl-full-episode-swarm-detail"),
        BUILTIN_QC_CPS_OVERLAPS_ID => Some("agent-workflow-tpl-qc-cps-detail"),
        BUILTIN_TYPESET_SIGNS_SCENE_ID => Some("agent-workflow-tpl-typeset-signs-detail"),
        BUILTIN_AUDIT_MISSING_FONTS_ID => Some("agent-workflow-tpl-audit-fonts-detail"),
        BUILTIN_CUT_BURN_PREVIEW_ID => Some("agent-workflow-tpl-preview-clip-detail"),
        _ => None,
    }
}

pub fn localized_template_name(tpl: &WorkflowTemplate, cx: &App) -> SharedString {
    if tpl.built_in
        && let Some(ftl) = builtin_template_title_id(&tpl.id)
    {
        return tr_cx(cx, ftl);
    }
    SharedString::from(tpl.name.clone())
}

pub fn localized_template_detail(tpl: &WorkflowTemplate, cx: &App) -> SharedString {
    if tpl.built_in
        && let Some(ftl) = builtin_template_detail_id(&tpl.id)
    {
        return tr_cx(cx, ftl);
    }
    SharedString::from(tpl.description.clone())
}

pub fn scope_label_id(scope: WorkflowScope) -> &'static str {
    match scope {
        WorkflowScope::BuiltIn => "agent-workflows-scope-builtin",
        WorkflowScope::User => "agent-workflows-scope-user",
        WorkflowScope::Project => "agent-workflows-scope-project",
    }
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct WorkflowFormDraft<'a> {
    pub name: Option<&'a str>,
    pub desc: Option<&'a str>,
    pub model: Option<&'a str>,
    pub skills: Option<&'a str>,
    pub swarm: Option<&'a str>,
    pub prompt: Option<&'a str>,
}

struct WorkflowFormInputs {
    name_input: Entity<InputState>,
    desc_input: Entity<InputState>,
    model_input: Entity<InputState>,
    skills_input: Entity<InputState>,
    swarm_input: Entity<InputState>,
    prompt_input: Entity<TextareaState>,
}

pub(super) struct WorkflowManagerDialogView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    opener_window: WindowId,
    fields_window: Option<WindowId>,
    closing: bool,
    dialog: Option<DialogWindowHandle>,
    close_focus: FocusHandle,
    pub editing_id: Option<String>,
    pub editing_scope: Option<WorkflowScope>,
    pub editing_form_open: bool,
    pub scope: WorkflowScope,
    pub mode: WorkflowMode,
    name_draft: String,
    desc_draft: String,
    model_draft: String,
    skills_draft: String,
    swarm_draft: String,
    prompt_draft: String,
    inputs: Option<WorkflowFormInputs>,
    focus_name_pending: bool,
    scroll: ScrollHandle,
    form_scroll: ScrollHandle,
    pub error: Option<SharedString>,
    _panel_sub: Option<Subscription>,
}

impl WorkflowManagerDialogView {
    fn new(
        panel: Entity<AgentPanelView>,
        controller: AgentController,
        default_scope: WorkflowScope,
        opener_window: WindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let panel_sub = cx.observe(&panel, |_, _, cx| cx.notify());
        Self {
            panel: panel.downgrade(),
            controller,
            opener_window,
            fields_window: None,
            closing: false,
            dialog: None,
            close_focus: cx.focus_handle().tab_stop(true),
            editing_id: None,
            editing_scope: None,
            editing_form_open: false,
            scope: default_scope,
            mode: WorkflowMode::Edit,
            name_draft: String::new(),
            desc_draft: String::new(),
            model_draft: String::new(),
            skills_draft: String::new(),
            swarm_draft: String::new(),
            prompt_draft: String::new(),
            inputs: None,
            focus_name_pending: false,
            scroll: ScrollHandle::new(),
            form_scroll: ScrollHandle::new(),
            error: None,
            _panel_sub: Some(panel_sub),
        }
    }

    fn default_custom_scope(&self) -> WorkflowScope {
        if self.controller.has_user_workflow_scope() {
            WorkflowScope::User
        } else {
            WorkflowScope::Project
        }
    }

    fn snapshot_drafts(&mut self, cx: &App) {
        if let Some(inputs) = &self.inputs {
            self.name_draft = inputs.name_input.read(cx).value().to_string();
            self.desc_draft = inputs.desc_input.read(cx).value().to_string();
            self.model_draft = inputs.model_input.read(cx).value().to_string();
            self.skills_draft = inputs.skills_input.read(cx).value().to_string();
            self.swarm_draft = inputs.swarm_input.read(cx).value().to_string();
            self.prompt_draft = inputs.prompt_input.read(cx).value().to_string();
        }
    }

    fn sync_inputs_from_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(inputs) = &self.inputs {
            let name = self.name_draft.clone();
            let desc = self.desc_draft.clone();
            let model = self.model_draft.clone();
            let skills = self.skills_draft.clone();
            let swarm = self.swarm_draft.clone();
            let prompt = self.prompt_draft.clone();
            inputs
                .name_input
                .update(cx, |i, cx| i.set_value(name, window, cx));
            inputs
                .desc_input
                .update(cx, |i, cx| i.set_value(desc, window, cx));
            inputs
                .model_input
                .update(cx, |i, cx| i.set_value(model, window, cx));
            inputs
                .skills_input
                .update(cx, |i, cx| i.set_value(skills, window, cx));
            inputs
                .swarm_input
                .update(cx, |i, cx| i.set_value(swarm, window, cx));
            inputs
                .prompt_input
                .update(cx, |i, cx| i.set_value(prompt, window, cx));
        }
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = window.window_handle().window_id();
        if self.fields_window == Some(here) && self.inputs.is_some() {
            if self.focus_name_pending && here != self.opener_window {
                self.focus_name_pending = false;
                if let Some(name_input) = self.inputs.as_ref().map(|i| i.name_input.clone()) {
                    window.defer(cx, move |window, cx| {
                        name_input.update(cx, |i, cx| i.focus(window, cx));
                    });
                }
            }
            return;
        }
        self.snapshot_drafts(cx);
        let name_ph = tr_cx(cx, "agent-workflows-field-name-placeholder").to_string();
        let desc_ph = tr_cx(cx, "agent-workflows-field-description-placeholder").to_string();
        let model_ph = tr_cx(cx, "agent-workflows-field-model-placeholder").to_string();
        let skills_ph = tr_cx(cx, "agent-workflows-field-skills-placeholder").to_string();
        let swarm_ph = tr_cx(cx, "agent-workflows-field-swarm-placeholder").to_string();
        let prompt_ph = tr_cx(cx, "agent-workflows-field-prompt-placeholder").to_string();

        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder(name_ph));
        let desc_input = cx.new(|cx| InputState::new(window, cx).placeholder(desc_ph));
        let model_input = cx.new(|cx| InputState::new(window, cx).placeholder(model_ph));
        let skills_input = cx.new(|cx| InputState::new(window, cx).placeholder(skills_ph));
        let swarm_input = cx.new(|cx| InputState::new(window, cx).placeholder(swarm_ph));
        let prompt_input = cx.new(|cx| TextareaState::new(window, cx).placeholder(prompt_ph));

        self.inputs = Some(WorkflowFormInputs {
            name_input: name_input.clone(),
            desc_input,
            model_input,
            skills_input,
            swarm_input,
            prompt_input,
        });
        self.fields_window = Some(here);
        self.sync_inputs_from_drafts(window, cx);
        if self.focus_name_pending && here != self.opener_window {
            self.focus_name_pending = false;
            window.defer(cx, move |window, cx| {
                name_input.update(cx, |i, cx| i.focus(window, cx));
            });
        }
    }

    pub(super) fn begin_create(
        &mut self,
        default_scope: WorkflowScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_id = None;
        self.editing_scope = None;
        self.editing_form_open = true;
        self.scope = default_scope;
        self.mode = WorkflowMode::Edit;
        self.error = None;
        self.name_draft.clear();
        self.desc_draft.clear();
        self.model_draft.clear();
        self.skills_draft.clear();
        self.swarm_draft.clear();
        self.prompt_draft.clear();
        self.focus_name_pending = true;
        self.sync_inputs_from_drafts(window, cx);
        cx.notify();
    }

    pub(super) fn begin_edit(
        &mut self,
        tpl: &WorkflowTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_id = Some(tpl.id.clone());
        let resolved_scope = if tpl.scope == WorkflowScope::BuiltIn {
            WorkflowScope::User
        } else {
            tpl.scope
        };
        self.editing_scope = Some(resolved_scope);
        self.editing_form_open = true;
        self.scope = resolved_scope;
        self.mode = tpl.workflow_mode;
        self.error = None;
        self.name_draft = tpl.name.clone();
        self.desc_draft = tpl.description.clone();
        self.model_draft = tpl
            .preferred_model
            .as_deref()
            .map(|m| m.replace('\t', "/"))
            .unwrap_or_default();
        self.skills_draft = tpl.skill_refs.join(", ");
        self.swarm_draft = tpl.swarm_preset.clone().unwrap_or_default();
        self.prompt_draft = tpl.prompt_template.clone();
        self.focus_name_pending = true;
        self.sync_inputs_from_drafts(window, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn set_form_values(
        &mut self,
        draft: WorkflowFormDraft<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(v) = draft.name {
            self.name_draft = v.to_owned();
        }
        if let Some(v) = draft.desc {
            self.desc_draft = v.to_owned();
        }
        if let Some(v) = draft.model {
            self.model_draft = v.to_owned();
        }
        if let Some(v) = draft.skills {
            self.skills_draft = v.to_owned();
        }
        if let Some(v) = draft.swarm {
            self.swarm_draft = v.to_owned();
        }
        if let Some(v) = draft.prompt {
            self.prompt_draft = v.to_owned();
        }
        self.sync_inputs_from_drafts(window, cx);
        cx.notify();
    }

    fn notify_panel(&self, cx: &mut Context<Self>) {
        let panel = self.panel.clone();
        cx.defer(move |cx| {
            let _ = panel.update(cx, |_, cx| cx.notify());
        });
    }

    pub(super) fn save_form(&mut self, cx: &mut Context<Self>) -> Result<WorkflowTemplate, String> {
        self.snapshot_drafts(cx);
        let name = self.name_draft.trim().to_owned();
        if name.is_empty() {
            self.error = Some(tr_cx(cx, "agent-workflows-error-name-required"));
            cx.notify();
            return Err("name required".to_owned());
        }
        let prompt = self.prompt_draft.trim().to_owned();
        if prompt.is_empty() {
            self.error = Some(tr_cx(cx, "agent-workflows-error-prompt-required"));
            cx.notify();
            return Err("prompt required".to_owned());
        }
        let description = self.desc_draft.trim().to_owned();
        let preferred_model = {
            let v = self.model_draft.trim().to_owned();
            (!v.is_empty()).then_some(v)
        };
        let skill_refs: Vec<String> = self
            .skills_draft
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let swarm_preset = {
            let v = self.swarm_draft.trim().to_owned();
            (!v.is_empty()).then_some(v)
        };
        let editing_old = self.editing_id.clone().zip(self.editing_scope);
        let id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| slugify_workflow_id(&name));
        let scope = self.scope;
        let mode = self.mode;

        let tpl = WorkflowTemplate {
            id,
            name,
            description,
            workflow_mode: mode,
            preferred_model,
            skill_refs,
            prompt_template: prompt,
            swarm_preset,
            built_in: false,
            scope,
        };
        let save_result = match editing_old {
            Some((old_id, old_scope)) => self
                .controller
                .update_workflow_template(old_scope, &old_id, scope, tpl),
            None => self.controller.create_workflow_template(scope, tpl),
        };
        match save_result {
            Ok(saved) => {
                self.editing_form_open = false;
                self.editing_id = None;
                self.editing_scope = None;
                self.error = None;
                push_toast("agent-workflows-saved-toast", cx);
                self.notify_panel(cx);
                cx.notify();
                Ok(saved)
            }
            Err(err) => {
                let msg = err.to_string();
                self.error = Some(SharedString::from(msg.clone()));
                cx.notify();
                Err(msg)
            }
        }
    }

    pub(super) fn duplicate_workflow(
        &mut self,
        source_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<WorkflowTemplate, String> {
        let target_scope = self.default_custom_scope();
        match self
            .controller
            .duplicate_workflow_template(source_id, target_scope)
        {
            Ok(copy) => {
                push_toast("agent-workflows-duplicated-toast", cx);
                self.notify_panel(cx);
                cx.notify();
                Ok(copy)
            }
            Err(err) => {
                let msg = err.to_string();
                self.error = Some(SharedString::from(msg.clone()));
                cx.notify();
                Err(msg)
            }
        }
    }

    pub(super) fn delete_workflow(
        &mut self,
        scope: WorkflowScope,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match self.controller.delete_workflow_template(scope, id) {
            Ok(()) => {
                push_toast("agent-workflows-deleted-toast", cx);
                self.notify_panel(cx);
                cx.notify();
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                self.error = Some(SharedString::from(msg.clone()));
                cx.notify();
                Err(msg)
            }
        }
    }

    fn run_workflow(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let id = id.to_owned();
        let launched = self
            .panel
            .update(cx, |panel, cx| panel.launch_workflow_template_only(&id, cx))
            .unwrap_or(Err("panel closed".to_owned()));
        if launched.is_ok() {
            self.closing = true;
            if let Some(dialog) = self.dialog.take() {
                cx.defer(move |cx| dialog.accept(cx));
            }
        } else if let Err(err) = launched {
            self.error = Some(SharedString::from(err));
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }
}

impl Render for WorkflowManagerDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let measuring = window.window_handle().window_id() == self.opener_window;
        if self.editing_form_open {
            self.ensure_inputs(window, cx);
        }
        let roles = active_theme(cx).roles;
        let line_color = colour_to_rgba(roles.line());
        let muted = colour_to_rgba(roles.muted());
        let text_color = colour_to_rgba(roles.text());
        let raised = colour_to_rgba(roles.raised());
        let accent = colour_to_rgba(roles.accent());
        let danger = colour_to_rgba(roles.danger());

        let templates = self.controller.workflow_templates();
        let has_user = self.controller.has_user_workflow_scope();
        let has_project = self.controller.has_project_workflow_scope();

        let body: AnyElement = if self.editing_form_open
            && let Some(inputs) = &self.inputs
        {
            let form_title = if self.editing_id.is_some() {
                tr_cx(cx, "agent-workflows-editor-edit-title")
            } else {
                tr_cx(cx, "agent-workflows-editor-create-title")
            };
            let mode_buttons = WorkflowMode::OFFERED
                .into_iter()
                .enumerate()
                .map(|(idx, mode)| {
                    let selected = self.mode == mode;
                    let btn = Button::new(("wfMode", idx), tr_cx(cx, workflow_mode_name_id(mode)));
                    let btn = if selected { btn.primary() } else { btn.flat() };
                    btn.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.mode = mode;
                        cx.notify();
                    }))
                });

            let scope_row = flow_row(cx)
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new("wfScopeUser", tr_cx(cx, "agent-workflows-scope-user"))
                        .disabled(!has_user)
                        .when(self.scope == WorkflowScope::User, Button::primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.scope = WorkflowScope::User;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("wfScopeProject", tr_cx(cx, "agent-workflows-scope-project"))
                        .disabled(!has_project)
                        .when(self.scope == WorkflowScope::Project, Button::primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.scope = WorkflowScope::Project;
                            cx.notify();
                        })),
                );

            let field_label = |ftl: &'static str| {
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(muted)
                    .child(tr_cx(cx, ftl))
            };

            let form = div()
                .id("agentWorkflowEditorForm")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.form_scroll)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .type_role(TypeRole::BODY, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(form_title),
                )
                .children(self.error.clone().map(|err| {
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(danger)
                        .child(err)
                }))
                .child(field_label("agent-workflows-field-name"))
                .child(
                    TextField::new("wfNameField", &inputs.name_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-name")),
                )
                .child(field_label("agent-workflows-field-description"))
                .child(
                    TextField::new("wfDescField", &inputs.desc_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-description")),
                )
                .child(field_label("agent-workflows-field-scope"))
                .child(scope_row)
                .child(field_label("agent-workflows-field-mode"))
                .child(flow_row(cx).gap(px(4.0)).children(mode_buttons))
                .child(field_label("agent-workflows-field-model"))
                .child(
                    TextField::new("wfModelField", &inputs.model_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-model")),
                )
                .child(field_label("agent-workflows-field-skills"))
                .child(
                    TextField::new("wfSkillsField", &inputs.skills_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-skills")),
                )
                .when(WorkflowMode::Swarm.is_offered(), |form| {
                    form.child(field_label("agent-workflows-field-swarm"))
                        .child(
                            TextField::new("wfSwarmField", &inputs.swarm_input)
                                .height(28.0)
                                .aria_label(tr_cx(cx, "agent-workflows-field-swarm")),
                        )
                })
                .child(field_label("agent-workflows-field-prompt"))
                .child(
                    div()
                        .h(px(88.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(line_color)
                        .bg(raised)
                        .p(px(4.0))
                        .child(Textarea::new(&inputs.prompt_input).appearance(false)),
                );

            scroll_area(
                div().flex_1().min_h_0().w_full(),
                form,
                ScrollBar::vertical("agentWorkflowFormScrollBar", &self.form_scroll),
            )
            .into_any_element()
        } else {
            let mut cards = Vec::with_capacity(templates.len());
            for (idx, tpl) in templates.into_iter().enumerate() {
                let id_run = tpl.id.clone();
                let id_dup = tpl.id.clone();
                let id_del = tpl.id.clone();
                let tpl_for_edit = tpl.clone();
                let scope = tpl.scope;
                let title = localized_template_name(&tpl, cx);
                let detail = localized_template_detail(&tpl, cx);
                let mode_label = tr_cx(cx, workflow_mode_name_id(tpl.workflow_mode));
                let scope_label = tr_cx(cx, scope_label_id(tpl.scope));

                let card = div()
                    .id(("wfCard", idx))
                    .p(px(10.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(raised)
                    .border_1()
                    .border_color(line_color)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        flow_row(cx)
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .type_role(TypeRole::BODY, cx)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_color)
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                            .child(
                                flow_row(cx)
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(ThemeMetrics::RADIUS))
                                            .border_1()
                                            .border_color(accent)
                                            .type_role(TypeRole::SMALL, cx)
                                            .text_color(accent)
                                            .child(mode_label),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(ThemeMetrics::RADIUS))
                                            .border_1()
                                            .border_color(line_color)
                                            .type_role(TypeRole::SMALL, cx)
                                            .text_color(muted)
                                            .child(scope_label),
                                    ),
                            ),
                    )
                    .when(!detail.is_empty(), |d| {
                        d.child(
                            div()
                                .type_role(TypeRole::SMALL, cx)
                                .text_color(muted)
                                .child(detail),
                        )
                    })
                    .child(
                        flow_row(cx)
                            .items_center()
                            .justify_end()
                            .gap(px(6.0))
                            .pt(px(4.0))
                            .child(
                                Button::new(
                                    ("wfRun", idx),
                                    tr_cx(cx, "agent-workflows-action-run"),
                                )
                                .primary()
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.run_workflow(&id_run, cx);
                                    },
                                )),
                            )
                            .child(
                                Button::new(
                                    ("wfDup", idx),
                                    tr_cx(cx, "agent-workflows-action-duplicate"),
                                )
                                .flat()
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        let _ = this.duplicate_workflow(&id_dup, cx);
                                    },
                                )),
                            )
                            .when(!tpl.built_in, |row| {
                                row.child(
                                    Button::new(
                                        ("wfEdit", idx),
                                        tr_cx(cx, "agent-workflows-action-edit"),
                                    )
                                    .flat()
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.begin_edit(&tpl_for_edit, window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    Button::new(
                                        ("wfDel", idx),
                                        tr_cx(cx, "agent-workflows-action-delete"),
                                    )
                                    .danger()
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            let _ = this.delete_workflow(scope, &id_del, cx);
                                        },
                                    )),
                                )
                            }),
                    );
                cards.push(card);
            }

            scroll_area(
                div().flex_1().min_h_0().w_full(),
                div()
                    .id("agentWorkflowList")
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(self.error.clone().map(|err| {
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(danger)
                            .child(err)
                    }))
                    .children(cards),
                ScrollBar::vertical("agentWorkflowListScrollBar", &self.scroll),
            )
            .into_any_element()
        };

        let root = div()
            .id("agentWorkflowManagerDialog")
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .type_role(TypeRole::BODY, cx)
            .text_color(text_color)
            .child(body);
        if measuring {
            root.w(px(WORKFLOW_DIALOG_DEFAULT_WIDTH))
                .h(px(WORKFLOW_DIALOG_DEFAULT_BODY_HEIGHT))
        } else {
            root.size_full()
        }
    }
}

impl DialogContent for WorkflowManagerDialogView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.editing_form_open {
            return Vec::new();
        }
        vec![
            Button::new("agentWorkflowsNew", tr_cx(cx, "agent-workflows-new"))
                .icon("add")
                .primary()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let scope = this.default_custom_scope();
                    this.begin_create(scope, window, cx);
                }))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.editing_form_open {
            let buttons = [
                Button::new("wfCancelEdit", tr_cx(cx, "agent-cancel"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.editing_form_open = false;
                        this.error = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                Button::new("wfSaveEdit", tr_cx(cx, "agent-workflows-save"))
                    .primary()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let _ = this.save_form(cx);
                    }))
                    .into_any_element(),
            ];
            let mut slots: Vec<Option<AnyElement>> = buttons.into_iter().map(Some).collect();
            return footer_order(&[FooterRole::Reject, FooterRole::Accept])
                .into_iter()
                .filter_map(|i| slots[i].take())
                .collect();
        }
        vec![
            Button::new("agentWorkflowsClose", tr_cx(cx, "agent-workflows-close"))
                .track_focus(&self.close_focus)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))
                .into_any_element(),
        ]
    }
}

fn push_toast(ftl_id: &str, cx: &mut App) {
    let msg = tr_cx(cx, ftl_id).to_string();
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |t, cx| {
            t.push(ToastLevel::Info, msg, Some(WORKFLOW_TOAST_TTL), cx);
        });
    }
}

impl AgentPanelView {
    pub(super) fn default_custom_workflow_scope(&self) -> WorkflowScope {
        if self.controller.has_user_workflow_scope() {
            WorkflowScope::User
        } else {
            WorkflowScope::Project
        }
    }

    pub fn open_workflow_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, handle)) = &self.workflow_manager_dialog
            && handle.is_open(cx)
        {
            handle.raise(cx);
            return;
        }
        self.workflow_manager_dialog = None;

        let panel = cx.entity();
        let panel_weak = panel.downgrade();
        let controller = self.controller.clone();
        let scope = self.default_custom_workflow_scope();
        let opener_window = window.window_handle().window_id();
        let view = cx
            .new(|cx| WorkflowManagerDialogView::new(panel, controller, scope, opener_window, cx));
        let mut spec = DialogWindowSpec::titled(WORKFLOW_DIALOG_ID, "agent-workflows-title");
        spec.modality = Modality::None;
        spec.resizable = true;
        spec.footer_rule = true;
        spec.smallest_width = Some(px(WORKFLOW_DIALOG_MIN_WIDTH));
        spec.smallest_height = Some(px(WORKFLOW_DIALOG_MIN_HEIGHT));
        spec.default_button = Some(view.read(cx).close_focus.clone());

        let accept_panel = panel_weak.clone();
        let accept_view = view.downgrade();
        spec.on_accept = Some(Rc::new(move |window, cx| {
            let _ = accept_panel.update(cx, |this, cx| {
                if this
                    .workflow_manager_dialog
                    .as_ref()
                    .is_some_and(|(v, _)| Some(v) == accept_view.upgrade().as_ref())
                {
                    this.workflow_manager_dialog = None;
                    this.focus_composer(window, cx);
                    cx.notify();
                }
            });
        }));
        let reject_panel = panel_weak;
        let reject_view = view.downgrade();
        spec.on_reject = Some(Rc::new(move |window, cx| {
            let _ = reject_panel.update(cx, |this, cx| {
                if this
                    .workflow_manager_dialog
                    .as_ref()
                    .is_some_and(|(v, _)| Some(v) == reject_view.upgrade().as_ref())
                {
                    this.workflow_manager_dialog = None;
                    this.focus_panel(window, cx);
                    cx.notify();
                }
            });
        }));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |this, _| this.dialog = Some(handle.clone()));
            self.workflow_manager_dialog = Some((view, handle));
        }
        cx.notify();
    }

    pub fn close_workflow_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, handle)) = self.workflow_manager_dialog.take() {
            handle.reject(cx);
        }
        self.focus_panel(window, cx);
        cx.notify();
    }

    pub fn is_workflow_manager_open(&self, cx: &App) -> bool {
        self.workflow_manager_dialog
            .as_ref()
            .is_some_and(|(_, handle)| handle.is_open(cx))
    }

    pub(super) fn launch_workflow_template_only(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let attachments = self.composer_view.read(cx).attachments().to_vec();
        let res = self
            .controller
            .launch_workflow_template(id, attachments, false);
        if res.is_ok() {
            let _ = self
                .composer_view
                .update(cx, |composer, cx| composer.take_attachments(cx));
            cx.notify();
        }
        res
    }

    pub fn launch_workflow_template(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let res = self.launch_workflow_template_only(id, cx);
        if res.is_ok() {
            if let Some((_, handle)) = self.workflow_manager_dialog.take() {
                handle.accept(cx);
            }
            self.focus_composer(window, cx);
            cx.notify();
        }
        res
    }

    pub fn save_workflow_manager_form(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<WorkflowTemplate, String> {
        let Some((view, handle)) = self.workflow_manager_dialog.as_ref() else {
            return Err("workflow manager not open".to_owned());
        };
        if !handle.is_open(cx) {
            return Err("workflow manager not open".to_owned());
        }
        view.clone().update(cx, |mgr, cx| mgr.save_form(cx))
    }

    pub fn duplicate_workflow_from_ui(
        &mut self,
        source_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<WorkflowTemplate, String> {
        if let Some((view, handle)) = self.workflow_manager_dialog.as_ref()
            && handle.is_open(cx)
        {
            return view
                .clone()
                .update(cx, |mgr, cx| mgr.duplicate_workflow(source_id, cx));
        }
        let target_scope = self.default_custom_workflow_scope();
        match self
            .controller
            .duplicate_workflow_template(source_id, target_scope)
        {
            Ok(copy) => {
                push_toast("agent-workflows-duplicated-toast", cx);
                cx.notify();
                Ok(copy)
            }
            Err(err) => Err(err.to_string()),
        }
    }

    pub fn delete_workflow_from_ui(
        &mut self,
        scope: WorkflowScope,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some((view, handle)) = self.workflow_manager_dialog.as_ref()
            && handle.is_open(cx)
        {
            return view
                .clone()
                .update(cx, |mgr, cx| mgr.delete_workflow(scope, id, cx));
        }
        match self.controller.delete_workflow_template(scope, id) {
            Ok(()) => {
                push_toast("agent-workflows-deleted-toast", cx);
                cx.notify();
                Ok(())
            }
            Err(err) => Err(err.to_string()),
        }
    }
}

/// Renders the one-click studio workflow template launcher shown on the AI Panel empty state.
/// Reads exclusively from the controller's in-memory cache (zero render-time disk I/O).
pub(super) fn render_empty_state_workflows(
    panel: gpui::WeakEntity<AgentPanelView>,
    templates: &[WorkflowTemplate],
    scroll: &ScrollHandle,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    let line_color = colour_to_rgba(roles.line());
    let muted = colour_to_rgba(roles.muted());
    let text_color = colour_to_rgba(roles.text());
    let raised = colour_to_rgba(roles.raised());
    let hover_bg = colour_to_rgba(roles.hover());
    let accent = colour_to_rgba(roles.accent());
    let pad = panel_padding_px();

    let panel_manage = panel.clone();
    let mut cards = Vec::with_capacity(templates.len());
    for (idx, tpl) in templates.iter().enumerate() {
        let tpl_id = tpl.id.clone();
        let panel_run = panel.clone();
        let title = localized_template_name(tpl, cx);
        let detail = localized_template_detail(tpl, cx);
        let mode_label = tr_cx(cx, workflow_mode_name_id(tpl.workflow_mode));
        let icon = if tpl.swarm_preset.is_some() {
            "ai-assistant"
        } else {
            "builtin-script"
        };

        let card = div()
            .id(("agentEmptyWorkflow", idx))
            .role(accesskit::Role::Button)
            .aria_label(title.clone())
            .w_full()
            .p(px(10.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(raised)
            .border_1()
            .border_color(line_color)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_: &ClickEvent, window, cx| {
                let id = tpl_id.clone();
                let _ = panel_run.update(cx, |panel, cx| {
                    let _ = panel.launch_workflow_template(&id, window, cx);
                });
            })
            .child(
                flow_row(cx)
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .pt(px(2.0))
                            .child(theme_icon(icon, 14.0, true, window, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                flow_row(cx)
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .type_role(TypeRole::BODY, cx)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_color)
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(ThemeMetrics::RADIUS))
                                            .border_1()
                                            .border_color(accent)
                                            .type_role(TypeRole::SMALL, cx)
                                            .text_color(accent)
                                            .child(mode_label),
                                    ),
                            )
                            .when(!detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .type_role(TypeRole::SMALL, cx)
                                        .text_color(muted)
                                        .child(detail),
                                )
                            }),
                    ),
            );
        cards.push(card);
    }

    let content = div()
        .id("agentEmptyWorkflows")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .p(pad)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            flow_row(cx)
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .type_role(TypeRole::BODY, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_color)
                        .child(tr_cx(cx, "agent-workflows-title")),
                )
                .child(
                    Button::new(
                        "agentEmptyManageWorkflows",
                        tr_cx(cx, "agent-workflows-manage"),
                    )
                    .flat()
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_manage
                            .update(cx, |panel, cx| panel.open_workflow_manager(window, cx));
                    }),
                ),
        )
        .child(div().flex().flex_col().gap(px(6.0)).children(cards));

    scroll_area(
        div()
            .flex_1()
            .min_h(px(super::AGENT_TIMELINE_MIN_HEIGHT_PX)),
        content,
        ScrollBar::vertical("agentEmptyWorkflowsScrollBar", scroll),
    )
    .into_any_element()
}
