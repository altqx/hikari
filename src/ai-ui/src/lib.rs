#![forbid(unsafe_code)]

use gpui::{App, SharedString};
use hikari_i18n::FluentArgs;
pub(crate) use hikari_shell::tr as tr_cx;
use hikari_shell::with_i18n;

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

pub(crate) fn tr_fmt_cx(cx: &App, id: &str, args: &FluentArgs<'_>) -> SharedString {
    with_i18n(cx, |i18n| i18n.format(id, args)).into()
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
