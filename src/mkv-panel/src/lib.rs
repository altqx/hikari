#![forbid(unsafe_code)]

pub mod chapter_draft;
pub mod chapters;
pub mod chapters_view;
pub mod controller;
pub mod views;

pub use chapters_view::{
    ADD_CHAPTER_COMMAND, ChaptersPanelRegistration, ChaptersPanelView, EDIT_CHAPTERS_COMMAND,
    SeekVideo, chapter_time, chapters_not_changed,
};
pub use controller::MuxQueueController;
pub use views::{MuxQueuePanelRegistration, MuxQueuePanelView, PANEL_CHAPTERS, PANEL_MUX_QUEUE};
