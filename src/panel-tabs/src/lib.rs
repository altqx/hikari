#![forbid(unsafe_code)]

pub mod association_offer;
pub mod tab_bar;

pub use association_offer::{
    AssociationOfferBarController, AssociationOfferLayout, AssociationOfferView, ControlRect,
    MIN_ASSOCIATION_TEXT_WIDTH, VISUAL_TOOL_RAIL_WIDTH,
};
pub use tab_bar::{
    AutosaveDialogState, CloseAllPromptState, CloseReviewRow, CloseReviewState, DroppedOpenResult,
    SaveAsDialogState, SubtitlesFromVideoPrompt, TabBarFocusKey, TabBarView, TabFolderEntry,
    TabMenuEntry, TabMenuSnapshot, TabWorkspaceController, VideoDetailsState,
    filter_legacy_autosaves, to_native_path,
};
