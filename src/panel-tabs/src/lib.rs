#![forbid(unsafe_code)]

pub mod background_open_ui;
pub mod document_tab_bar;

pub use background_open_ui::{
    CancelOpenCallback, OpenToastSync, format_open_file_size, format_open_toast_message,
    open_progress_fraction,
};
pub use document_tab_bar::{DocumentTab, DocumentTabBar, DocumentTabBarEvent, TabReview};
