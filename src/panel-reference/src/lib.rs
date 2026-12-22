#![forbid(unsafe_code)]

mod comparison;
mod menu;
mod navigation;
mod occurrences;
mod panel;
mod toolbar;

pub use comparison::{
    COMPARE_WITH_REFERENCE_COMMAND_ID, ReferenceComparison, can_compare_with_reference,
};
pub use menu::{ReferenceMenuItem, context_menu};
pub use navigation::{LinkedSource, NavigationStep, ReferenceNavigation};
pub use occurrences::{AlsoInRow, also_in, file_title};
pub use panel::{
    MIN_BODY_ROWS, MIN_BODY_WIDTH, PANEL_REFERENCE, ReferenceAction, ReferencePanel,
    clipboard_action, dock_title,
};
pub use toolbar::{ReferenceToolbar, TOOLBAR_BUTTON_COMMAND, ToolbarState, toolbar_button_action};
