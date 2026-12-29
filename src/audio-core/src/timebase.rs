#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioVideoFrame {
    pub previous_ms: i32,
    pub start_ms: i32,
    pub next_ms: i32,
    pub start_snap_ms: i32,
    pub end_snap_ms: i32,
}
