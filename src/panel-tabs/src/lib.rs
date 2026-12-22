#![forbid(unsafe_code)]

pub mod association_offer;
pub mod background_open_ui;
pub mod close_review;
pub mod document_tab_bar;
pub mod recovery;
pub mod reference_comparison;
pub mod tab_bar;

pub use association_offer::{
    AssociationOfferBarController, AssociationOfferLayout, AssociationOfferView, ControlRect,
    MIN_ASSOCIATION_TEXT_WIDTH, VISUAL_TOOL_RAIL_WIDTH,
};
pub use background_open_ui::{
    BackgroundOpenOutcome, CancelOpenCallback, OpenToastSync, format_open_file_size,
    format_open_toast_message, open_progress_fraction,
};
pub use close_review::{
    CloseDecision, CloseReason, CloseReviewController, CloseReviewView, CloseWindowPanels,
    ConvertToAssPrompt, FreedMemoryHook, FreedMemoryReclaimer, KanjiPairStatus, KanjiTimerBridge,
    KanjiTimerPair, MultiCloseReview, ReviewDocumentRow, ReviewSaveAsPicker, SingleCloseQuestion,
};
pub use document_tab_bar::{DocumentTab, DocumentTabBar, DocumentTabBarEvent, TabReview};
pub use recovery::{
    AutosaveDateRange, AutosaveDialogRow, AutosaveEntryKind, AutosavesDialogView, BeforeWriteHook,
    HomeContinueCardState, RecoveryAutosavesDialog, RecoveryBundleSummary, RecoveryCoordinator,
    RecoveryGenerationSummary, RecoveryOptions, StartupRecoveryBarState,
};
pub use reference_comparison::{
    ComparisonMenuState, ComparisonStyleMenuItem, FocusedGrid, GridPreviewMenuState,
    PanelOptionsEntry, ReferenceA11yNames, ReferenceComparisonController,
    ReferenceOccurrenceMenuState, ReferenceOccurrenceRow, ReferencePanelView, selection_over,
    theme_comparison_colours,
};
pub use tab_bar::{
    AutosaveDialogState, CloseAllPromptState, CloseReviewRow, CloseReviewState, DroppedOpenResult,
    SaveAsDialogState, SubtitlesFromVideoPrompt, TabBarFocusKey, TabBarView, TabFolderEntry,
    TabMenuEntry, TabMenuSnapshot, TabWorkspaceController, VideoDetailsState,
    filter_legacy_autosaves, to_native_path,
};
