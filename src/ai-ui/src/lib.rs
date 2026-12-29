#![forbid(unsafe_code)]

use gpui::{App, SharedString};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::I18nHandle;

pub mod agent_panel;
pub mod commands;
pub mod component_section;
mod direction;
mod inline_menu;
pub mod inline_ui;
pub mod model_picker;
pub mod quick_actions;
pub mod restore_dialog;
pub mod review;
pub mod review_panel;
pub mod review_strip;
pub mod settings_bridge;
pub mod settings_page;
mod translation_run;
mod widgets;

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
}

pub(crate) fn tr_cx(cx: &App, id: &str) -> SharedString {
    if let Some(handle) = cx.try_global::<I18nHandle>() {
        SharedString::from(handle.0.read(cx).runtime().get(id).into_owned())
    } else {
        BUNDLED_I18N.with(|i18n| SharedString::from(i18n.get(id).into_owned()))
    }
}

pub(crate) fn tr_fmt_cx(cx: &App, id: &str, args: &FluentArgs<'_>) -> SharedString {
    if let Some(handle) = cx.try_global::<I18nHandle>() {
        SharedString::from(handle.0.read(cx).runtime().format(id, args))
    } else {
        BUNDLED_I18N.with(|i18n| SharedString::from(i18n.format(id, args)))
    }
}

pub use agent_panel::{
    AgentPanelRegistration, AgentPanelView, PANEL_AGENT, RestoreCheckpointOutcome,
    RestoreCheckpointRequest, TimelineAction, restore_checkpoint_via_review_hub,
};
pub use commands::{CMD_SHOW_AI_AGENT, register_ai_commands};
pub use inline_ui::InlineAiLayer;
pub use quick_actions::{QuickActionPopoverView, install_quick_actions};
pub use review::{AiReviewHub, ReviewHubChanged, ReviewedDocumentEdited};
pub use review_panel::ReviewPanelRegistration;
pub use settings_bridge::{
    AiSettingsBridge, AiSettingsBridgeHandle, AiSettingsTargets, new_ai_settings_store,
};
pub use settings_page::{AI_SETTINGS_PAGE_ID, AiSettingsPageRegistration};
