pub(crate) use hikari_ai_ui::PANEL_AGENT as AGENT;
pub(crate) use hikari_audio_panel::AUDIO_PANEL_ID as AUDIO;
pub(crate) use hikari_automation_ui::{
    PANEL_AUTOMATION as AUTOMATION, PANEL_TEMPLATE_EDITOR as TEMPLATE,
};
pub(crate) use hikari_editor::EDITOR_PANEL_NAME as EDITOR;
pub(crate) use hikari_mkv_panel::{PANEL_CHAPTERS as CHAPTERS, PANEL_MUX_QUEUE as MUX_QUEUE};
pub(crate) use hikari_node_panel::{
    PANEL_NODE_GRAPH as NODE_GRAPH, PANEL_NODE_INSPECTOR as NODE_INSPECTOR,
    PANEL_NODE_SOURCES as NODE_SOURCES,
};
pub(crate) use hikari_panel_explorer::explorer::EXPLORER_PANEL_NAME as EXPLORER;
pub(crate) use hikari_panel_grid::PANEL_GRID as GRID;
pub(crate) use hikari_panel_video::PANEL_VIDEO as VIDEO;
pub(crate) use hikari_panel_workspace::{PANEL_HISTORY as HISTORY, PANEL_LOG as LOG};
pub(crate) use hikari_plugins_ui::PANEL_PLUGINS as PLUGINS;
use hikari_shell::HotkeyWindow;
pub(crate) use hikari_spelling_ui::SPELLCHECKER_PANEL_NAME as SPELLCHECKER;
pub(crate) use hikari_tools_ui::{
    ATTACHMENTS_PANEL_NAME as ATTACHMENTS, EXPORT_PANEL_NAME as EXPORT, FIND_PANEL_NAME as SEARCH,
    KANJI_TIMER_PANEL_NAME as KANJI_TIMER, PROBLEMS_PANEL_NAME as QC_NOTES,
    REMOVE_TAGS_PANEL_NAME as REMOVE_TAGS, SELECT_LINES_PANEL_NAME as SELECT_LINES,
    SHIFT_TIMES_PANEL_NAME as TIMING, STYLE_MANAGER_PANEL_NAME as STYLES,
};
pub(crate) use hikari_vcs_panel::{
    PANEL_PULL_REQUESTS as PULL_REQUESTS, PANEL_SOURCE_CONTROL as SOURCE_CONTROL,
};

pub(crate) const REFERENCE: &str = "Reference";
pub(crate) const ORIGINAL: &str = "Original";
pub(crate) const POSTPROCESSOR: &str = "Postprocessor";
pub(crate) const REVIEW: &str = "Review";

pub(crate) fn icon(panel: &str) -> &'static str {
    match panel {
        AGENT => "ai-assistant",
        REVIEW => "review-panel",
        SEARCH => "search",
        SELECT_LINES => "select-lines",
        TIMING => "timing-assistant",
        POSTPROCESSOR => "timing-postprocessor",
        REMOVE_TAGS => "remove-tags",
        ATTACHMENTS => "attach",
        KANJI_TIMER => "kanji-timer",
        EXPORT => "export",
        HISTORY => "history",
        STYLES => "styles",
        QC_NOTES => "qc-notes",
        EXPLORER => "explorer",
        CHAPTERS => "chapters",
        MUX_QUEUE => "mux-queue",
        SOURCE_CONTROL => "source-control",
        PULL_REQUESTS => "pull-request",
        SPELLCHECKER => "spellchecker",
        LOG => "log",
        TEMPLATE => "template-editor",
        AUTOMATION => "automation-manager",
        NODE_GRAPH | NODE_INSPECTOR => "node-editor",
        NODE_SOURCES => "node-library",
        REFERENCE => "reference",
        ORIGINAL => "comment-original",
        _ => "panels",
    }
}

pub(crate) fn shares_space_with(panel: &str) -> &'static [&'static str] {
    match panel {
        AUDIO => &[EDITOR, ORIGINAL, GRID],
        EDITOR => &[AUDIO, ORIGINAL],
        ORIGINAL => &[AUDIO, EDITOR],
        GRID => &[AUDIO, REFERENCE],
        REFERENCE => &[GRID],
        _ => &[],
    }
}

pub(crate) fn side_bar_may_hold(panel: &str) -> bool {
    !matches!(panel, GRID | VIDEO | AUDIO | EDITOR)
}

pub(crate) const AI_SIDE_BAR: [&str; 2] = [AGENT, REVIEW];
pub(crate) const TOOLS_SIDE_BAR: [&str; 12] = [
    EXPLORER,
    SOURCE_CONTROL,
    PULL_REQUESTS,
    MUX_QUEUE,
    SEARCH,
    SELECT_LINES,
    TIMING,
    POSTPROCESSOR,
    HISTORY,
    STYLES,
    QC_NOTES,
    PLUGINS,
];

pub(crate) const BESIDE_FIND: [&str; 5] =
    [SELECT_LINES, REMOVE_TAGS, ATTACHMENTS, EXPORT, CHAPTERS];

pub(crate) const MINIMUM_BODIES: [(&str, f32, f32); 23] = [
    (GRID, 240.0, 66.0),
    (REFERENCE, 240.0, 66.0),
    (LOG, 440.0, 76.0),
    (STYLES, 180.0, 120.0),
    (EXPLORER, 180.0, 160.0),
    (SOURCE_CONTROL, 240.0, 240.0),
    (PULL_REQUESTS, 240.0, 240.0),
    (HISTORY, 220.0, 160.0),
    (SELECT_LINES, 280.0, 160.0),
    (TIMING, 280.0, 160.0),
    (POSTPROCESSOR, 280.0, 160.0),
    (REMOVE_TAGS, 280.0, 280.0),
    (ATTACHMENTS, 220.0, 160.0),
    (KANJI_TIMER, 280.0, 240.0),
    (EXPORT, 280.0, 240.0),
    (QC_NOTES, 300.0, 220.0),
    (TEMPLATE, 360.0, 260.0),
    (AUTOMATION, 240.0, 160.0),
    (REVIEW, 240.0, 160.0),
    (AGENT, 300.0, 240.0),
    (NODE_GRAPH, 320.0, 240.0),
    (NODE_INSPECTOR, 240.0, 200.0),
    (NODE_SOURCES, 260.0, 160.0),
];

pub(crate) const TAB_HEADER_PANELS: [&str; 13] = [
    TEMPLATE,
    REFERENCE,
    SPELLCHECKER,
    STYLES,
    NODE_GRAPH,
    NODE_SOURCES,
    EXPLORER,
    GRID,
    SEARCH,
    LOG,
    ORIGINAL,
    NODE_INSPECTOR,
    VIDEO,
];

pub(crate) const BOTTOM_DOCKS: [&str; 3] = [REFERENCE, SPELLCHECKER, LOG];

pub(crate) fn shortcut_scope(panel: &str) -> Option<HotkeyWindow> {
    match panel {
        GRID => Some(HotkeyWindow::Grid),
        EDITOR => Some(HotkeyWindow::Editor),
        VIDEO => Some(HotkeyWindow::Video),
        AUDIO => Some(HotkeyWindow::Audio),
        NODE_GRAPH => Some(HotkeyWindow::NodeGraph),
        _ => None,
    }
}
