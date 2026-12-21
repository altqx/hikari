#![forbid(unsafe_code)]

pub mod add_popup;
pub mod add_popup_view;
pub mod catalogue_text;
pub mod controller;
pub mod field_values;
pub mod geometry;
pub mod graph_menus;
pub mod graph_view;
pub mod inspector_view;
pub mod library_dialog;
pub mod mode_bar;
pub mod panels;
pub mod sources_view;
pub mod state;
pub mod text;
pub mod trust_bar;
pub mod video_badge;
pub mod widgets;

pub use add_popup::{
    ADD_POPUP_VIEWPORT_HEIGHT, AddNodePopupState, AddPopupMode, AddPopupPreview, AddPopupRow,
    AddPopupRowKind, CATEGORY_CHIPS, DroppedWireOrigin, LibraryDialogRow, NodeLibraryDialogState,
    SHIFT_ADD_OFFSET,
};
pub use catalogue_text::{
    FormattedSegment, calculate_note, choice_group_title, choice_title, field_display_name,
    format_inline_code, node_category_title, node_field_summary, node_summary, node_title,
    plain_without_backticks, untranslated_catalogue_text,
};
pub use controller::{
    ApplyProgress, CanvasCardField, CanvasFrameItem, CanvasNodeItem, CanvasPortItem,
    CanvasWireItem, CatalogueEntry, ClockFn, CompareController, Confirmation, ConnectChoice,
    FormChoiceItem, FormFieldRow, FormModel, FormTagRow, GraphEntry, InspectorModel,
    LastApplySummary, LibraryTier, LuaFactory, NameProblem, NodeEffectsController,
    PluginContentGraph, PluginGraphEntry, PluginGraphGroup, ProblemItem, SnippetItem,
    SourceLineRow, SourcesFilter, UrlOpener, WireProblem, WiredInputRow, port_type_title_id,
};
pub use field_values::{
    TagFieldMeta, field_json, field_refusal, node_name_refusal, range_text, tag_field_meta,
};
pub use graph_view::{NodeGraphView, PANEL_NODE_GRAPH};
pub use inspector_view::{NodeInspectorView, PANEL_NODE_INSPECTOR};
pub use library_dialog::{NodeLibraryDialog, open_library_dialog};
pub use mode_bar::NodeModeBarView;
pub use panels::{NodeGraphRegistration, NodeInspectorRegistration, NodeSourcesRegistration};
pub use sources_view::{NodeSourcesView, PANEL_NODE_SOURCES};
pub use state::{
    COMMAND_NODE_EFFECTS, NodeEffects, NodeEffectsEvent, NodeEffectsHandle,
    register_node_effects_command,
};
pub use video_badge::{VideoNodeOverlay, video_node_badge, video_node_overlay};

thread_local! {
    static BUNDLED_I18N: hikari_i18n::I18n = hikari_i18n::I18n::bundled();
}

pub(crate) fn with_bundled_i18n<R>(f: impl FnOnce(&hikari_i18n::I18n) -> R) -> R {
    BUNDLED_I18N.with(f)
}
