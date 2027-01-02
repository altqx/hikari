#![forbid(unsafe_code)]

mod chapter_commands;
mod chapter_fields;
mod chapter_tree;
pub mod chapters;
mod chapters_view;
pub mod frames;
pub mod languages;
pub mod queue_view;

pub use chapter_commands::{
    add_edition, edit_chapters, renumber_names, shift_times, snap_to_frames, takes_an_edition,
};
pub use chapters_view::{
    ADD_CHAPTER_COMMAND, ChapterVideo, ChaptersPanelRegistration, ChaptersPanelView,
    EDIT_CHAPTERS_COMMAND, PANEL_CHAPTERS, SeekVideo, ShownVideoTime, chapter_time,
    chapters_not_changed,
};
pub use queue_view::{
    BatchNews, MUX_ALL_COMMAND, MUX_CHANGED_COMMAND, MuxQueueAction, MuxQueueHandle,
    MuxQueuePanelRegistration, MuxQueuePanelView, PANEL_MUX_QUEUE,
};
