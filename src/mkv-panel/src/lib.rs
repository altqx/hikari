#![forbid(unsafe_code)]

pub mod controller;
pub mod views;

pub use controller::{ChapterRow, ChaptersController, MuxQueueController};
pub use views::{
    ChaptersPanelRegistration, ChaptersPanelView, MuxQueuePanelRegistration, MuxQueuePanelView,
    PANEL_CHAPTERS, PANEL_MUX_QUEUE,
};
