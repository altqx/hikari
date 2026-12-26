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

pub(crate) fn tr_bundled(id: &str) -> String {
    BUNDLED_I18N.with(|i18n| i18n.get(id).into_owned())
}

pub(crate) fn tr_fmt_bundled(id: &str, args: &FluentArgs<'_>) -> String {
    BUNDLED_I18N.with(|i18n| i18n.format(id, args))
}

pub use agent_panel::{
    AGENT_CHIP_FOLD_THRESHOLD, AGENT_CHIP_HEIGHT_PX, AGENT_CHIP_RADIUS_PX,
    AGENT_COMPOSER_LINE_HEIGHT_PX, AGENT_COMPOSER_MAX_LINES, AGENT_COMPOSER_RADIUS_PX,
    AGENT_HEADER_HEIGHT_PX, AGENT_SEND_HEIGHT_PX, AGENT_TIMELINE_MIN_HEIGHT_PX, ActionDockView,
    AgentPanelRegistration, AgentPanelView, BatchEditMode, BatchEditSpec, BibleFilter,
    BurnedClipSpec, COMPACT_MAX_WIDTH_PX, ChangeCardState, ComposerMetrics, ComposerView,
    DOUBLE_ESCAPE_WINDOW_MS, DoubleEscapeTracker, FrameSource, HonyaBibleDrawerState, HonyaLockCb,
    InlineSpan, MarkdownBlock, OutcomeStage, OutcomeWorkGroup, PANEL_AGENT, PanelHeaderView,
    PanelLayoutTier, PendingActionEntry, QaFilter, RestoreCheckpointCb, RestoreCheckpointOutcome,
    RestoreCheckpointRequest, RewindScope, SPLIT_RAIL_WIDTH_PX, STUDIO_CONVERSATION_MAX_WIDTH_PX,
    STUDIO_INSPECTOR_WIDTH_PX, STUDIO_MIN_WIDTH_PX, STUDIO_RAIL_WIDTH_PX, StreamingTailView,
    StudioInspectorView, SwarmBoardView, SwarmOverviewView, SwarmQaTimelineState, SwarmTab,
    ThreadRailView, ThreadScope, ThreadStatusFilter, TimelineAction, TimelineActionCb, TimelineRow,
    TimelineView, VISUAL_CACHE_MAX_BYTES, VISUAL_CACHE_MAX_ENTRIES, VISUAL_MAX_DIMENSION_PX,
    VISUAL_MAX_ENCODED_BASE64_BYTES, VisualCompareMode, VisualCompareSpec, VisualCompareState,
    VisualReviewCache, build_timeline_rows, classify_outcome_stage, collect_pending_actions,
    compute_composer_metrics, compute_popup_rect_above, compute_word_diff_runs,
    format_approval_summary, format_scope_badge, format_timestamp_ms, group_workers_by_outcome,
    is_groupable_read_tool, is_pending_action_item, parse_batch_edit_item, parse_burned_clip_item,
    parse_confined_clip_id, parse_inlines, parse_line_pill_at, parse_markdown,
    parse_swarm_model_value, parse_timestamp_at, parse_visual_compare_item,
    pending_action_index_set, quiet_title_point_size, restore_checkpoint_via_review_hub,
    swarm_run_state_label_id, validate_png_header, visible_file_chips, word_diff_styled_text,
    worker_state_label_id,
};
pub use commands::{
    CMD_AI_ACTIONS, CMD_KEEP_AI_CHANGE, CMD_KEEP_ALL_AI_CHANGES, CMD_NEW_AI_THREAD,
    CMD_NEXT_AI_CHANGE, CMD_PREVIOUS_AI_CHANGE, CMD_REPEAT_AI_ACTION, CMD_SHOW_AI_AGENT,
    CMD_SHOW_AI_REVIEW, CMD_UNDO_AI_CHANGE, CMD_UNDO_ALL_AI_CHANGES, all_ai_hotkey_symbols,
    has_ai_token, register_ai_commands,
};
pub use component_section::AiComponentSectionView;
pub use inline_ui::{
    CatchUp, INLINE_AI_OVERLAY_ID, INLINE_LANGUAGES, InlineAiBoxView, InlineAiLayer,
    InlineAiLayerHandle, InlineBoxRequest, InlineTextField, attach_inline_notify,
    format_inline_doing, format_inline_money, format_inline_notice, open_ai_settings,
};
pub use model_picker::{ModelPickerEvent, ModelPickerItems, ModelPickerView, model_picker_texts};
pub use quick_actions::{
    QuickActionPopoverView, install_quick_actions, preset_detail_id, preset_label_id,
};
pub use restore_dialog::open_restore_checkpoint;
pub use review::{
    AiReviewHandle, AiReviewHub, FsReviewDisk, KeptFile, PANEL_REVIEW, ReviewHubAsk,
    ReviewHubChanged, ReviewedDocumentEdited,
};
pub use review_panel::{ReviewPanelRegistration, ReviewPanelView};
pub use review_strip::{ReviewStripView, review_strip, word_diff_runs};
pub use settings_bridge::{
    AI_BRIDGED_SETTING_IDS, AiSettingsBridge, AiSettingsBridgeHandle, AiSettingsTargets,
    flush_ai_settings_outbound, is_ai_bridged_setting, new_ai_settings_store,
};
pub use settings_page::{
    AI_SETTINGS_PAGE_ID, AI_SETTINGS_PAGE_ORDER, AiSettingsPageRegistration, AiSettingsPageView,
};
