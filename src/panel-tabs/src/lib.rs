#![forbid(unsafe_code)]

pub mod association_offer;
pub mod background_open_ui;
pub mod document_tab_bar;
pub mod tab_bar;

pub use association_offer::{
    AssociationOfferBarController, AssociationOfferLayout, AssociationOfferView, ControlRect,
    MIN_ASSOCIATION_TEXT_WIDTH, VISUAL_TOOL_RAIL_WIDTH,
};
pub use background_open_ui::{
    BackgroundOpenOutcome, CancelOpenCallback, OpenToastSync, format_open_file_size,
    format_open_toast_message, open_progress_fraction,
};
pub use document_tab_bar::{DocumentTab, DocumentTabBar, DocumentTabBarEvent, TabReview};
pub use tab_bar::{
    AutosaveDialogState, CloseAllPromptState, CloseReviewRow, CloseReviewState, DroppedOpenResult,
    SaveAsDialogState, SubtitlesFromVideoPrompt, TabBarFocusKey, TabBarView, TabFolderEntry,
    TabMenuEntry, TabMenuSnapshot, TabWorkspaceController, VideoDetailsState,
    filter_legacy_autosaves, to_native_path,
};
