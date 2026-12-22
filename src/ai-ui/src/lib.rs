#![forbid(unsafe_code)]

use gpui::{App, SharedString};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::I18nHandle;

pub mod agent_panel;
pub mod commands;
pub mod component_section;
pub mod inline_ui;
pub mod model_picker;
pub mod search_suggestions;
pub mod settings_bridge;
pub mod settings_page;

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

pub(crate) fn tr_bundled(id: &str) -> String {
    BUNDLED_I18N.with(|i18n| i18n.get(id).into_owned())
}

pub(crate) fn tr_fmt_bundled(id: &str, args: &FluentArgs<'_>) -> String {
    BUNDLED_I18N.with(|i18n| i18n.format(id, args))
}

pub use agent_panel::{
    AGENT_CHIP_FOLD_THRESHOLD, AGENT_CHIP_HEIGHT_PX, AGENT_CHIP_RADIUS_PX,
    AGENT_COMPOSER_LINE_HEIGHT_PX, AGENT_COMPOSER_MAX_LINES, AGENT_COMPOSER_RADIUS_PX,
    AGENT_HEADER_HEIGHT_PX, AGENT_SEND_HEIGHT_PX, AGENT_TIMELINE_MIN_HEIGHT_PX, AgentPanelFocus,
    AgentPanelRegistration, AgentPanelView, ComposerFocusOrigin, ComposerMetrics, PANEL_AGENT,
    compute_composer_metrics, compute_popup_rect_above, format_approval_summary,
    quiet_title_point_size, visible_file_chips,
};
pub use commands::{
    CMD_AI_ACTIONS, CMD_NEW_AI_THREAD, CMD_REPEAT_AI_ACTION, CMD_SHOW_AI_AGENT, CMD_SHOW_AI_REVIEW,
    all_ai_hotkey_symbols, has_ai_token, register_ai_commands,
};
pub use component_section::AiComponentSectionView;
pub use inline_ui::{
    INLINE_AI_OVERLAY_ID, InlineAiBarEvent, InlineAiBarView, InlineAiBoxView, InlineAiMenuItem,
    attach_inline_notify, build_inline_ai_menu, format_inline_doing, format_inline_money,
};
pub use model_picker::{ModelPickerEvent, ModelPickerItems, ModelPickerView, model_picker_texts};
pub use search_suggestions::{SearchSuggestionActivated, SearchSuggestionsView};
pub use settings_bridge::{
    AI_BRIDGED_SETTING_IDS, AiSettingsBridge, AiSettingsBridgeHandle, AiSettingsTargets,
    flush_ai_settings_outbound, is_ai_bridged_setting, new_ai_settings_store,
};
pub use settings_page::{
    AI_SETTINGS_PAGE_ID, AI_SETTINGS_PAGE_ORDER, AiSettingsPageRegistration, AiSettingsPageView,
    LOW_RIGHTS_WARNING_TEXT,
};
