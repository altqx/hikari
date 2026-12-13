#![forbid(unsafe_code)]

pub mod add_popup;
pub mod canvas;
pub mod catalogue_text;
pub mod controller;
pub mod field_values;
pub mod inspector_layout;
pub mod views;

pub use add_popup::{
    ADD_POPUP_VIEWPORT_HEIGHT, AddNodePopupState, AddPopupMode, AddPopupPreview, AddPopupRow,
    AddPopupRowKind, CATEGORY_CHIPS, DroppedWireOrigin, LibraryDialogRow, NodeLibraryDialogState,
    SHIFT_ADD_OFFSET,
};
pub use canvas::{
    CARD_MAX_WIDTH, CARD_MIN_WIDTH, CARD_PAD_Y, CARD_ROW_HEIGHT, CARD_TITLE_HEIGHT,
    ContextMenuKind, FRAME_DEFAULT_HEIGHT, FRAME_DEFAULT_WIDTH, FRAME_HEADER_HEIGHT,
    FRAME_MIN_HEIGHT, FRAME_MIN_WIDTH, FRAME_PAD, FrameResizeEdge, GRID_STEP,
    InlineCardEditorState, MINIMAP_HEIGHT, MINIMAP_WIDTH, NodeCanvasState, RectF, RerouteSelection,
    TRUST_BAR_HEIGHT, card_height, card_rect, card_width, frame_rect, input_point, output_point,
    wire_ends, wire_point, wire_polyline,
};
pub use catalogue_text::{
    FormattedSegment, calculate_note, choice_group_title, choice_title, field_display_name,
    format_inline_code, node_category_title, node_field_summary, node_summary, node_title,
    plain_without_backticks, untranslated_catalogue_text,
};
pub use controller::{
    ApplyProgress, CanvasCardField, CanvasFrameItem, CanvasNodeItem, CanvasPortItem,
    CanvasWireItem, CatalogueEntry, ClockFn, CompareController, ConnectChoice, FormChoiceItem,
    FormFieldRow, FormModel, FormTagRow, GraphEntry, InspectorModel, LastApplySummary, LibraryTier,
    LuaFactory, NodeEffectsController, PluginContentGraph, PluginGraphEntry, PluginGraphGroup,
    ProblemItem, SnippetItem, SourceLineRow, SourcesFilter, UrlOpener, WiredInputRow,
};
pub use field_values::{
    TagFieldMeta, field_json, field_refusal, node_name_refusal, range_text, tag_field_meta,
};
pub use inspector_layout::{
    ChoiceDropdownKeyOutcome, ChoiceDropdownRow, ChoiceDropdownRowKind, ChoiceDropdownState,
    ComputedFieldLayout, ComputedInspectorLayout, FIELD_CONTROL_HEIGHT, FieldControlKind,
    GraphRenameBoxState, INSPECTOR_PADDING, MAX_INSPECTOR_LABEL_WIDTH, ModeBarProblemRow,
    ModeBarProblemsPill, NodeGraphExportRow, NodeGraphMenuEntry, NodeGraphMenuModel,
    NumberScrubInteraction, classify_field_control, compute_inspector_layout,
    compute_inspector_layout_i18n, display_field_label, display_field_label_i18n,
    mode_bar_problems_pill, mode_bar_problems_pill_i18n, node_graph_menu, node_graph_menu_i18n,
    video_node_badge_text, video_node_badge_text_i18n,
};
pub use views::{NodePanelRegistration, NodePanelView, NodeShortcutsView, PANEL_NODE_EFFECTS};

thread_local! {
    static BUNDLED_I18N: hikari_i18n::I18n = hikari_i18n::I18n::bundled();
}

pub(crate) fn with_bundled_i18n<R>(f: impl FnOnce(&hikari_i18n::I18n) -> R) -> R {
    BUNDLED_I18N.with(f)
}
