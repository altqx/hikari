use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputState, Textarea, TextareaState};
use hikari_ai::thread::WorkflowMode;
use hikari_ai::workflows::{
    BUILTIN_AUDIT_MISSING_FONTS_ID, BUILTIN_CUT_BURN_PREVIEW_ID, BUILTIN_FULL_EPISODE_SWARM_ID,
    BUILTIN_QC_CPS_OVERLAPS_ID, BUILTIN_TYPESET_SIGNS_SCENE_ID, WorkflowScope, WorkflowTemplate,
    slugify_workflow_id,
};
use hikari_shell::controls::{Button, ScrollBar, TextField, scroll_area, theme_icon};
use hikari_shell::{ToastHandle, ToastLevel, active_theme, colour_to_rgba, panel_padding_px};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use super::AgentPanelView;
use super::popups::{window_modal, workflow_mode_name_id};
use crate::direction::flow_row;
use crate::tr_cx;

const WORKFLOW_TOAST_TTL: Duration = Duration::from_secs(4);
const WORKFLOW_MODES: [WorkflowMode; 5] = [
    WorkflowMode::Ask,
    WorkflowMode::Edit,
    WorkflowMode::Plan,
    WorkflowMode::Honya,
    WorkflowMode::Swarm,
];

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

pub(super) struct WorkflowManagerState {
    pub editing_id: Option<String>,
    pub editing_scope: Option<WorkflowScope>,
    pub editing_form_open: bool,
    pub scope: WorkflowScope,
    pub mode: WorkflowMode,
    pub name_input: Entity<InputState>,
    pub desc_input: Entity<InputState>,
    pub model_input: Entity<InputState>,
    pub skills_input: Entity<InputState>,
    pub swarm_input: Entity<InputState>,
    pub prompt_input: Entity<TextareaState>,
    pub scroll: ScrollHandle,
    pub error: Option<SharedString>,
}

impl WorkflowManagerState {
    pub(super) fn new(default_scope: WorkflowScope, window: &mut Window, cx: &mut App) -> Self {
        let name_ph = tr_cx(cx, "agent-workflows-field-name-placeholder").to_string();
        let desc_ph = tr_cx(cx, "agent-workflows-field-description-placeholder").to_string();
        let model_ph = tr_cx(cx, "agent-workflows-field-model-placeholder").to_string();
        let skills_ph = tr_cx(cx, "agent-workflows-field-skills-placeholder").to_string();
        let swarm_ph = tr_cx(cx, "agent-workflows-field-swarm-placeholder").to_string();
        let prompt_ph = tr_cx(cx, "agent-workflows-field-prompt-placeholder").to_string();

        Self {
            editing_id: None,
            editing_scope: None,
            editing_form_open: false,
            scope: default_scope,
            mode: WorkflowMode::Edit,
            name_input: cx.new(|cx| InputState::new(window, cx).placeholder(name_ph)),
            desc_input: cx.new(|cx| InputState::new(window, cx).placeholder(desc_ph)),
            model_input: cx.new(|cx| InputState::new(window, cx).placeholder(model_ph)),
            skills_input: cx.new(|cx| InputState::new(window, cx).placeholder(skills_ph)),
            swarm_input: cx.new(|cx| InputState::new(window, cx).placeholder(swarm_ph)),
            prompt_input: cx.new(|cx| TextareaState::new(window, cx).placeholder(prompt_ph)),
            scroll: ScrollHandle::new(),
            error: None,
        }
    }

    pub(super) fn begin_create(
        &mut self,
        default_scope: WorkflowScope,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.editing_id = None;
        self.editing_scope = None;
        self.editing_form_open = true;
        self.scope = default_scope;
        self.mode = WorkflowMode::Edit;
        self.error = None;
        self.name_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.desc_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.model_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.skills_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.swarm_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.prompt_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
    }

    pub(super) fn begin_edit(&mut self, tpl: &WorkflowTemplate, window: &mut Window, cx: &mut App) {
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
        self.name_input
            .update(cx, |i, cx| i.set_value(tpl.name.clone(), window, cx));
        self.desc_input
            .update(cx, |i, cx| i.set_value(tpl.description.clone(), window, cx));
        let display_model = tpl
            .preferred_model
            .as_deref()
            .map(|m| m.replace('\t', "/"))
            .unwrap_or_default();
        self.model_input.update(cx, |i, cx| {
            i.set_value(display_model, window, cx);
        });
        self.skills_input.update(cx, |i, cx| {
            i.set_value(tpl.skill_refs.join(", "), window, cx);
        });
        self.swarm_input.update(cx, |i, cx| {
            i.set_value(tpl.swarm_preset.clone().unwrap_or_default(), window, cx);
        });
        self.prompt_input.update(cx, |i, cx| {
            i.set_value(tpl.prompt_template.clone(), window, cx);
        });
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
        if self.workflow_manager.is_none() {
            let scope = self.default_custom_workflow_scope();
            self.workflow_manager = Some(WorkflowManagerState::new(scope, window, cx));
        }
        cx.notify();
    }

    pub fn close_workflow_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workflow_manager = None;
        self.focus_panel(window, cx);
        cx.notify();
    }

    pub fn is_workflow_manager_open(&self) -> bool {
        self.workflow_manager.is_some()
    }

    pub fn launch_workflow_template(
        &mut self,
        id: &str,
        window: &mut Window,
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
            self.workflow_manager = None;
            self.focus_composer(window, cx);
            cx.notify();
        }
        res
    }

    pub fn save_workflow_manager_form(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<WorkflowTemplate, String> {
        let Some(mgr) = self.workflow_manager.as_mut() else {
            return Err("workflow manager not open".to_owned());
        };
        let name = mgr.name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            mgr.error = Some(tr_cx(cx, "agent-workflows-error-name-required"));
            cx.notify();
            return Err("name required".to_owned());
        }
        let prompt = mgr.prompt_input.read(cx).value().trim().to_owned();
        if prompt.is_empty() {
            mgr.error = Some(tr_cx(cx, "agent-workflows-error-prompt-required"));
            cx.notify();
            return Err("prompt required".to_owned());
        }
        let description = mgr.desc_input.read(cx).value().trim().to_owned();
        let preferred_model = {
            let v = mgr.model_input.read(cx).value().trim().to_owned();
            (!v.is_empty()).then_some(v)
        };
        let skill_refs: Vec<String> = mgr
            .skills_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let swarm_preset = {
            let v = mgr.swarm_input.read(cx).value().trim().to_owned();
            (!v.is_empty()).then_some(v)
        };
        let editing_old = mgr.editing_id.clone().zip(mgr.editing_scope);
        let id = mgr
            .editing_id
            .clone()
            .unwrap_or_else(|| slugify_workflow_id(&name));
        let scope = mgr.scope;
        let mode = mgr.mode;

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
                if let Some(mgr) = self.workflow_manager.as_mut() {
                    mgr.editing_form_open = false;
                    mgr.editing_id = None;
                    mgr.editing_scope = None;
                    mgr.error = None;
                }
                push_toast("agent-workflows-saved-toast", cx);
                cx.notify();
                Ok(saved)
            }
            Err(err) => {
                let msg = err.to_string();
                if let Some(mgr) = self.workflow_manager.as_mut() {
                    mgr.error = Some(SharedString::from(msg.clone()));
                }
                cx.notify();
                Err(msg)
            }
        }
    }

    pub fn duplicate_workflow_from_ui(
        &mut self,
        source_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<WorkflowTemplate, String> {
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
            Err(err) => {
                let msg = err.to_string();
                if let Some(mgr) = self.workflow_manager.as_mut() {
                    mgr.error = Some(SharedString::from(msg.clone()));
                }
                cx.notify();
                Err(msg)
            }
        }
    }

    pub fn delete_workflow_from_ui(
        &mut self,
        scope: WorkflowScope,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match self.controller.delete_workflow_template(scope, id) {
            Ok(()) => {
                push_toast("agent-workflows-deleted-toast", cx);
                cx.notify();
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                if let Some(mgr) = self.workflow_manager.as_mut() {
                    mgr.error = Some(SharedString::from(msg.clone()));
                }
                cx.notify();
                Err(msg)
            }
        }
    }

    pub(super) fn render_workflow_manager_modal(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mgr = self.workflow_manager.as_ref()?;
        let roles = active_theme(cx).roles;
        let line_color = colour_to_rgba(roles.line());
        let muted = colour_to_rgba(roles.muted());
        let text_color = colour_to_rgba(roles.text());
        let raised = colour_to_rgba(roles.raised());
        let panel_bg = colour_to_rgba(roles.panel());
        let accent = colour_to_rgba(roles.accent());
        let danger = colour_to_rgba(roles.danger());

        let templates = self.controller.workflow_templates();
        let has_user = self.controller.has_user_workflow_scope();
        let has_project = self.controller.has_project_workflow_scope();

        let header = flow_row(cx)
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .pb(px(8.0))
            .border_b_1()
            .border_color(line_color)
            .child(
                div()
                    .type_role(TypeRole::BODY, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_cx(cx, "agent-workflows-title")),
            )
            .child(
                flow_row(cx)
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new("agentWorkflowsNew", tr_cx(cx, "agent-workflows-new"))
                            .icon("add")
                            .primary()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let scope = this.default_custom_workflow_scope();
                                if let Some(mgr) = this.workflow_manager.as_mut() {
                                    mgr.begin_create(scope, window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("agentWorkflowsClose", tr_cx(cx, "agent-workflows-close"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_workflow_manager(window, cx);
                            })),
                    ),
            );

        let body: AnyElement = if mgr.editing_form_open {
            let form_title = if mgr.editing_id.is_some() {
                tr_cx(cx, "agent-workflows-editor-edit-title")
            } else {
                tr_cx(cx, "agent-workflows-editor-create-title")
            };
            let mode_buttons = WORKFLOW_MODES.into_iter().enumerate().map(|(idx, mode)| {
                let selected = mgr.mode == mode;
                let btn = Button::new(("wfMode", idx), tr_cx(cx, workflow_mode_name_id(mode)));
                let btn = if selected { btn.primary() } else { btn.flat() };
                btn.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(m) = this.workflow_manager.as_mut() {
                        m.mode = mode;
                    }
                    cx.notify();
                }))
            });

            let scope_row = flow_row(cx)
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new("wfScopeUser", tr_cx(cx, "agent-workflows-scope-user"))
                        .disabled(!has_user)
                        .when(mgr.scope == WorkflowScope::User, Button::primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(m) = this.workflow_manager.as_mut() {
                                m.scope = WorkflowScope::User;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("wfScopeProject", tr_cx(cx, "agent-workflows-scope-project"))
                        .disabled(!has_project)
                        .when(mgr.scope == WorkflowScope::Project, Button::primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(m) = this.workflow_manager.as_mut() {
                                m.scope = WorkflowScope::Project;
                            }
                            cx.notify();
                        })),
                );

            let field_label = |ftl: &'static str| {
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(muted)
                    .child(tr_cx(cx, ftl))
            };

            div()
                .id("agentWorkflowEditorForm")
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .type_role(TypeRole::BODY, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(form_title),
                )
                .children(mgr.error.clone().map(|err| {
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(danger)
                        .child(err)
                }))
                .child(field_label("agent-workflows-field-name"))
                .child(
                    TextField::new("wfNameField", &mgr.name_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-name")),
                )
                .child(field_label("agent-workflows-field-description"))
                .child(
                    TextField::new("wfDescField", &mgr.desc_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-description")),
                )
                .child(field_label("agent-workflows-field-scope"))
                .child(scope_row)
                .child(field_label("agent-workflows-field-mode"))
                .child(flow_row(cx).gap(px(4.0)).children(mode_buttons))
                .child(field_label("agent-workflows-field-model"))
                .child(
                    TextField::new("wfModelField", &mgr.model_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-model")),
                )
                .child(field_label("agent-workflows-field-skills"))
                .child(
                    TextField::new("wfSkillsField", &mgr.skills_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-skills")),
                )
                .child(field_label("agent-workflows-field-swarm"))
                .child(
                    TextField::new("wfSwarmField", &mgr.swarm_input)
                        .height(28.0)
                        .aria_label(tr_cx(cx, "agent-workflows-field-swarm")),
                )
                .child(field_label("agent-workflows-field-prompt"))
                .child(
                    div()
                        .h(px(88.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(line_color)
                        .bg(raised)
                        .p(px(4.0))
                        .child(Textarea::new(&mgr.prompt_input).appearance(false)),
                )
                .child(
                    flow_row(cx)
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(4.0))
                        .child(
                            Button::new("wfCancelEdit", tr_cx(cx, "agent-cancel")).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(m) = this.workflow_manager.as_mut() {
                                        m.editing_form_open = false;
                                        m.error = None;
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            Button::new("wfSaveEdit", tr_cx(cx, "agent-workflows-save"))
                                .primary()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let _ = this.save_workflow_manager_form(cx);
                                })),
                        ),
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
                                    move |this, _: &ClickEvent, window, cx| {
                                        let _ = this.launch_workflow_template(&id_run, window, cx);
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
                                        let _ = this.duplicate_workflow_from_ui(&id_dup, cx);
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
                                            if let Some(m) = this.workflow_manager.as_mut() {
                                                m.begin_edit(&tpl_for_edit, window, cx);
                                            }
                                            cx.notify();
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
                                            let _ =
                                                this.delete_workflow_from_ui(scope, &id_del, cx);
                                        },
                                    )),
                                )
                            }),
                    );
                cards.push(card);
            }

            scroll_area(
                div().w_full().max_h(px(420.0)),
                div()
                    .id("agentWorkflowList")
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .max_h(px(420.0))
                    .overflow_y_scroll()
                    .track_scroll(&mgr.scroll)
                    .children(mgr.error.clone().map(|err| {
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(danger)
                            .child(err)
                    }))
                    .children(cards),
                ScrollBar::vertical("agentWorkflowListScrollBar", &mgr.scroll),
            )
            .into_any_element()
        };

        let dialog = div()
            .id("agentWorkflowManagerDialog")
            .occlude()
            .w(px(540.0))
            .max_w(window.viewport_size().width - px(32.0))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(panel_bg)
            .border_1()
            .border_color(line_color)
            .shadow_lg()
            .type_role(TypeRole::BODY, cx)
            .text_color(text_color)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.close_workflow_manager(window, cx);
            }))
            .child(header)
            .child(body);

        Some(window_modal(window, dialog))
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
