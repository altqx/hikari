use std::collections::HashMap;
use std::sync::Arc;

use hikari_hss::LineStatus;
use hikari_subtitle::LineId;

/// What a `.hss` says about its Lines that a Line can't hold.
pub type SourceRows = Arc<HashMap<LineId, SourceRow>>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceRow {
    /// `None` for the file's own Lines.
    pub kind: Option<SourceKind>,
    pub speaker: Option<String>,
    pub status: Option<LineStatus>,
    pub open_notes: Vec<SourceNote>,
    pub tool: Option<SourceTool>,
}

/// The tool whose block makes Lines from this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTool {
    Gradient,
    Layers,
    Frames,
    Motion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    Karaoke(Vec<StripSyllable>),
    KaraokePart { block: LineId, translation: bool },
    Included { file: String },
}

/// One box of a karaoke row; a highlight is a box without text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripSyllable {
    pub text: String,
    pub duration_ms: u64,
    pub word_break_after: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceNote {
    pub review: bool,
    pub text: String,
}
