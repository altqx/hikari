#![forbid(unsafe_code)]

pub mod announce;
pub mod snapshot;
pub mod table;

pub use announce::{GridAnnouncementTracker, LivePoliteness, PendingAnnouncement};
pub use snapshot::{A11yAriaData, A11yNodeData, A11yNodeView, A11yTreeSnapshot, SnapshotError};
pub use table::{
    A11yColumnKey, A11yLineKey, CellKey, CellSnapshot, ColumnHeaderSnapshot, FoldState,
    MAX_FRAME_CELLS, TableFrameSnapshot, ViewportWindow, VirtualTableSource,
    format_cell_description, sync_frame,
};
