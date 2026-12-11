#![forbid(unsafe_code)]

pub mod announce;
pub mod snapshot;
pub mod table;

pub use announce::{GridAnnouncementTracker, LivePoliteness, PendingAnnouncement};
pub use snapshot::{A11yFrameInfo, A11yNodeData, A11yNodeView, A11yTreeSnapshot, SnapshotError};
pub use table::{
    A11yColumnKey, A11yLineKey, CachedCell, CellKey, ColumnHeaderSnapshot,
    DEFAULT_CELL_CACHE_CAPACITY, FoldState, TableFrameSnapshot, ViewportWindow, VirtualTableCache,
    VirtualTableSource, format_cell_description, nearest_shown_row,
};
