#![forbid(unsafe_code)]

pub mod chapter_draft;
pub mod chapters;
pub mod chapters_view;
pub mod queue_view;

pub use chapters_view::{
    ADD_CHAPTER_COMMAND, ChaptersPanelRegistration, ChaptersPanelView, EDIT_CHAPTERS_COMMAND,
    PANEL_CHAPTERS, SeekVideo, chapter_time, chapters_not_changed,
};
pub use queue_view::{
    BatchNews, MUX_ALL_COMMAND, MUX_CHANGED_COMMAND, MuxQueueAction, MuxQueueHandle,
    MuxQueuePanelRegistration, MuxQueuePanelView, PANEL_MUX_QUEUE,
};
