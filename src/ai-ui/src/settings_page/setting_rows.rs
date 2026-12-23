use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_settings::{SettingValue, SettingsFile, WindowId, ids as setting_ids};
use hikari_shell::SettingsHandle;
use hikari_shell::controls::{Button, CheckBox, ControlColours, TextField, ToolButton, rgba};

use super::AiSettingsPageView;
use super::parts::{form_row, row, tr_arg};
use crate::tr_cx;

/// A setting the page shows but only the settings file can change.
pub(super) struct FileSetting {
    setting: &'static str,
    label: &'static str,
    text: Entity<InputState>,
}

impl FileSetting {
    fn new(
        setting: &'static str,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<AiSettingsPageView>,
    ) -> Self {
        Self {
            setting,
            label,
            text: cx.new(|cx| InputState::new(window, cx)),
        }
    }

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
        .map(|(setting, label)| Self::new(setting, label, window, cx))
    }

    pub(super) fn never_sent(window: &mut Window, cx: &mut Context<AiSettingsPageView>) -> Self {
        Self::new(
            setting_ids::AI_EXCLUDE,
            "options-never-send-to-ai",
            window,
            cx,
        )
    }
}

fn setting_text(value: SettingValue) -> String {
    match value {
        SettingValue::List(items) => items.join(", "),
        SettingValue::Text(text) => text,
        SettingValue::Int(_) | SettingValue::Bool(_) => String::new(),
    }
}

fn open_settings_file(cx: &mut App) {
    let file = cx
        .try_global::<SettingsHandle>()
        .and_then(|settings| settings.0.read(cx).file_store())
        .map(|store| store.files().path(SettingsFile::Settings));
    if let Some(file) = file {
        cx.open_with_system(&file);
    }
}

fn changed(setting: &str, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        settings
            .0
            .read(cx)
            .modified_setting_ids(WindowId::YOURS)
            .contains(&setting)
    })
}

fn reset(setting: &str, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |settings, cx| settings.reset(setting, cx));
    }
}

fn setting_label(setting: &'static str, label: SharedString, cx: &App) -> Div {
    let header = row(cx).gap(px(6.0)).child(label.clone());
    if !changed(setting, cx) {
        return header;
    }
    let muted = rgba(ControlColours::active(cx).muted);
    header
        .child(div().text_color(muted).child(tr_cx(cx, "options-changed")))
        .child(
            ToolButton::new(
                format!("{setting}.reset"),
                "restore-default",
                tr_arg(cx, "options-reset-980860cb", &label),
            )
            .tip(tr_cx(cx, "options-reset-to-the-default"))
            .on_click(move |_, _, cx| reset(setting, cx)),
        )
}

impl AiSettingsPageView {
    pub(super) fn file_setting_row(
        &self,
        setting: &FileSetting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let stored = setting_text(self.stored(setting.setting, cx));
        if setting.text.read(cx).value() != stored.as_str() {
            setting
                .text
                .update(cx, |text, cx| text.set_value(stored, window, cx));
        }
        let label = tr_cx(cx, setting.label);
        let open = Button::new(
            format!("{}.openFile", setting.setting),
            tr_cx(cx, "options-open-settings-file"),
        )
        .icon("folder-open")
        .on_click(|_, _, cx| open_settings_file(cx));
        let field = TextField::new(format!("setting_{}", setting.setting), &setting.text)
            .read_only(true)
            .aria_label(label.clone());
        form_row(
            setting.setting,
            setting_label(setting.setting, label, cx),
            row(cx)
                .child(div().flex_1().min_w_0().child(field))
                .child(open),
            cx,
        )
        .into_any_element()
    }

    pub(super) fn setting_check(
        &self,
        setting: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> CheckBox {
        self.named_setting_check(setting, tr_cx(cx, label), cx)
    }

    pub(super) fn named_setting_check(
        &self,
        setting: &'static str,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> CheckBox {
        let on = self.stored(setting, cx) == SettingValue::Bool(true);
        let this = cx.entity().downgrade();
        CheckBox::new(format!("setting_{setting}"), label)
            .inset(1.0, 9.0)
            .wrap()
            .checked(on)
            .on_toggle(move |on, _, cx| {
                let _ = this.update(cx, |this, cx| this.put(setting, on, cx));
            })
    }
}
