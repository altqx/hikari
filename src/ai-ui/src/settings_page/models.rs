use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AppContext as _, Bounds, Context, Div, Entity, FocusHandle, IntoElement, ParentElement as _,
    Pixels, SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_ai::model_picker::ModelPickerRequest;
use hikari_ai::providers::{ROLES, Role, role_id};
use hikari_settings::{SettingValue, SettingsFile, ids as setting_ids};
use hikari_shell::SettingsHandle;
use hikari_shell::controls::{Button, TextField};

use super::AiSettingsPageView;
use super::parts::{form_row, muted_text, row, section, tracked};
use crate::model_picker::{ModelPickerEvent, ModelPickerView, model_picker_texts};
use crate::tr_cx;

pub(super) const CHOICE_WIDTH: f32 = 420.0;

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Chat => "options-chat",
        Role::Translator => "options-translator",
        Role::Reviewer => "options-reviewer",
        Role::Vision => "options-vision",
        Role::Judge => "options-judge",
    }
}

pub(super) struct RoleButton {
    role: Role,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
}

impl RoleButton {
    pub(super) fn all(cx: &Context<AiSettingsPageView>) -> Vec<Self> {
        ROLES
            .into_iter()
            .map(|role| Self {
                role,
                bounds: Rc::default(),
                focus: cx.focus_handle().tab_stop(true),
            })
            .collect()
    }
}

pub(super) struct RolePicker {
    view: Entity<ModelPickerView>,
    _events: Subscription,
}

pub(super) struct FileSetting {
    setting: &'static str,
    label: &'static str,
    text: Entity<InputState>,
}

impl FileSetting {
    pub(super) fn translation_models(
        window: &mut Window,
        cx: &mut Context<AiSettingsPageView>,
    ) -> [Self; 2] {
        [
            (
                setting_ids::TRANSLATION_TRANSLATOR,
                "options-translator-model",
            ),
            (setting_ids::TRANSLATION_REVIEWER, "options-reviewer-model"),
        ]
        .map(|(setting, label)| Self {
            setting,
            label,
            text: cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                state.set_readonly(true, cx);
                state
            }),
        })
    }
}

fn setting_text(value: SettingValue) -> String {
    match value {
        SettingValue::List(items) => items.join(", "),
        SettingValue::Text(text) => text,
        SettingValue::Int(_) | SettingValue::Bool(_) => String::new(),
    }
}

fn open_settings_file(cx: &mut gpui::App) {
    let file = cx
        .try_global::<SettingsHandle>()
        .and_then(|settings| settings.0.read(cx).file_store())
        .map(|store| store.files().path(SettingsFile::Settings));
    if let Some(file) = file {
        cx.open_with_system(&file);
    }
}

impl AiSettingsPageView {
    fn open_role_picker(&mut self, role: Role, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = self.role_buttons.iter().find(|button| button.role == role) else {
            return;
        };
        let control = button.bounds.get();
        let within = self.page_bounds.get();
        let current = self.role_model(role);
        let controller = self.controller.clone();
        let items_for = Rc::new(move |filter: &str, cx: &mut gpui::App| {
            let request = ModelPickerRequest {
                texts: model_picker_texts(cx),
                current: current.clone(),
                filter: filter.to_owned(),
                empty_choice: (role != Role::Chat)
                    .then(|| tr_cx(cx, "options-same-as-chat").to_string()),
                ..ModelPickerRequest::default()
            };
            controller.role_picker_items(role, request)
        });
        let view = cx.new(|cx| ModelPickerView::new(items_for, window, cx));
        let events = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            if let ModelPickerEvent::Chosen(value) = event {
                this.choose_model(role, value, window, cx);
            }
            this.role_picker = None;
            cx.notify();
        });
        view.update(cx, |view, cx| view.open_at(control, within, window, cx));
        self.role_picker = Some(RolePicker {
            view,
            _events: events,
        });
        cx.notify();
    }

    fn choose_model(
        &mut self,
        role: Role,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = BTreeMap::from([(role_id(role).to_owned(), value.to_owned())]);
        self.controller.apply_roles(&chosen);
        if let Some(button) = self.role_buttons.iter().find(|button| button.role == role) {
            window.focus(&button.focus, cx);
        }
    }

    pub(super) fn refresh_role_picker(&mut self, cx: &mut Context<Self>) {
        if !self.ai_on() {
            self.role_picker = None;
        } else if let Some(picker) = &self.role_picker {
            picker.view.update(cx, |view, cx| view.refresh(cx));
        }
    }

    pub(super) fn role_picker_view(&self) -> Option<Entity<ModelPickerView>> {
        self.role_picker.as_ref().map(|picker| picker.view.clone())
    }

    fn role_model(&self, role: Role) -> String {
        let mut roles = self.controller.roles();
        roles.remove(role_id(role)).unwrap_or_default()
    }

    pub(super) fn models_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let settings = self
            .translation_models
            .take()
            .unwrap_or_else(|| FileSetting::translation_models(window, cx));
        for setting in &settings {
            let stored = setting_text(self.stored(setting.setting, cx));
            if setting.text.read(cx).value() != stored.as_str() {
                setting
                    .text
                    .update(cx, |text, cx| text.set_value(stored, window, cx));
            }
        }
        let mut rows = div();
        for setting in &settings {
            let label = tr_cx(cx, setting.label);
            let open = Button::new(
                SharedString::from(format!("{}.openFile", setting.setting)),
                tr_cx(cx, "options-open-settings-file"),
            )
            .icon("folder-open")
            .on_click(|_, _, cx| open_settings_file(cx));
            let field = TextField::new(format!("setting_{}", setting.setting), &setting.text)
                .aria_label(label.clone());
            rows = rows.child(form_row(
                setting.setting,
                label,
                row(cx)
                    .child(div().flex_1().min_w_0().child(field))
                    .child(open),
                cx,
            ));
        }
        self.translation_models = Some(settings);
        let has_provider = !self.controller.providers().is_empty();
        let controller = self.controller.clone();
        rows = rows.child(
            row(cx).justify_end().child(
                Button::new("aiRefreshModels", tr_cx(cx, "options-refresh-models"))
                    .icon("refresh")
                    .disabled(!has_provider)
                    .on_click(move |_, _, _| controller.refresh_models_in_background()),
            ),
        );
        let role_rows: Vec<_> = self
            .role_buttons
            .iter()
            .map(|button| self.role_row(button, has_provider, cx).into_any_element())
            .collect();
        rows = rows.children(role_rows).child(muted_text(
            0.0,
            tr_cx(cx, "options-a-role-without-its-own"),
            cx,
        ));
        section(tr_cx(cx, "options-models"), true, None, rows, cx)
    }

    fn role_row(
        &self,
        button: &RoleButton,
        has_provider: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let role = button.role;
        let name = tr_cx(cx, role_name(role));
        let text = if has_provider {
            let model = self.controller.model_label(&self.role_model(role));
            model.map_or_else(
                || {
                    tr_cx(
                        cx,
                        if role == Role::Chat {
                            "agent-choose-a-model"
                        } else {
                            "options-same-as-chat"
                        },
                    )
                },
                SharedString::from,
            )
        } else {
            tr_cx(cx, "options-add-a-provider-first")
        };
        let choice = Button::new(("aiRole", role as usize), text)
            .opens_list()
            .aria_label(name.clone())
            .disabled(!has_provider)
            .track_focus(&button.focus)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_role_picker(role, window, cx);
            }));
        form_row(
            ("aiRoleRow", role as usize),
            name,
            tracked(&button.bounds, choice)
                .w_full()
                .max_w(px(CHOICE_WIDTH)),
            cx,
        )
    }
}
