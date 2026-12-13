#![forbid(unsafe_code)]

pub mod arrangement;
pub mod karaoke;
pub mod preset_tiers;
pub mod presets;
pub mod shell_dock;
pub mod translation;
pub mod typesetting;
pub mod workspace_layout;

pub use karaoke::{
    FoldedGridController, FoldedRowSummary, KaraokeArrangement, KaraokeModeController,
    TYPING_BURST_GAP_MS,
};
pub use preset_tiers::{
    ExportRecipe, ExportRecipeStep, PresetCategory, PresetRow, ShiftSettings, TieredDialogPresets,
    TieredExportRecipes, TieredShiftPresetStore,
};
pub use presets::{
    PRESET_EDITING, PRESET_KARAOKE, PRESET_NAMES, PRESET_TIMING, PRESET_TRANSLATION,
    PRESET_TYPESETTING, PanelRect, PresetArrangement, PresetModeEvent, PresetModeTracker,
    preset_mode,
};
pub use translation::{
    ActiveWindow, FocusField, ORIGINAL_TOOLBAR_FOLDED_WIDTH, ORIGINAL_TOOLBAR_FULL_WIDTH,
    OriginalTextSlot, OriginalToolbarAction, OriginalToolbarLayout,
    TRANSLATION_QUESTION_BUTTON_HEIGHT, TRANSLATION_QUESTION_WIDTH, TranslationModeController,
    TranslationProgress, TranslationQuestionKind, TranslationTabHost,
};
pub use typesetting::{
    STYLE_HEADER_COMMANDS, StyleHeaderCommand, StyleRow, StylesPanelController,
    TypesettingArrangement, array_choice_text_colour, strip_ass_override_tags,
};
