use std::ops::Range;

use hikari_subtitle::LineId;

/// Editable field targeted by a cross-panel focus or diagnostic jump.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EditorField {
    #[default]
    Text,
    Translation,
    Actor,
    Effect,
    Style,
    Start,
    End,
    Duration,
    Layer,
    MarginL,
    MarginR,
    MarginV,
}

/// Coordinate space of a span inside the edit box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextOffsetSpace {
    #[default]
    RawUtf8,
    DisplayUtf8,
    RawUtf16,
}

/// Request from Search/Replace, Problems, Spelling, or commands to focus a line and span in the edit box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorFocusRequest {
    pub document_id: Option<u64>,
    pub line: Option<LineId>,
    pub field: EditorField,
    pub byte_range: Option<Range<usize>>,
    pub space: TextOffsetSpace,
    pub select_all: bool,
    pub reveal_panel: bool,
    /// False keeps keyboard focus where it is and only shows the line and selection.
    pub take_focus: bool,
    pub seq: u64,
}

/// Latest-wins monotonic channel delivering [`EditorFocusRequest`]s to the edit box without panel coupling.
#[derive(Clone, Debug, Default)]
pub struct EditorFocusChannel {
    latest: Option<EditorFocusRequest>,
    next_seq: u64,
}

impl EditorFocusChannel {
    pub const fn new() -> Self {
        Self {
            latest: None,
            next_seq: 1,
        }
    }

    pub fn request(
        &mut self,
        line: Option<LineId>,
        field: EditorField,
        byte_range: Option<Range<usize>>,
        space: TextOffsetSpace,
        select_all: bool,
        reveal_panel: bool,
    ) -> u64 {
        self.push(EditorFocusRequest {
            document_id: None,
            line,
            field,
            byte_range,
            space,
            select_all,
            reveal_panel,
            take_focus: true,
            seq: 0,
        })
    }

    /// Shows `line` and selects `byte_range` in the edit box without taking keyboard focus.
    pub fn select_only(
        &mut self,
        line: Option<LineId>,
        field: EditorField,
        byte_range: Option<Range<usize>>,
        space: TextOffsetSpace,
    ) -> u64 {
        self.push(EditorFocusRequest {
            document_id: None,
            line,
            field,
            byte_range,
            space,
            select_all: false,
            reveal_panel: false,
            take_focus: false,
            seq: 0,
        })
    }

    fn push(&mut self, mut request: EditorFocusRequest) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        request.seq = seq;
        self.latest = Some(request);
        seq
    }

    pub fn latest(&self) -> Option<&EditorFocusRequest> {
        self.latest.as_ref()
    }

    pub fn take_if_newer(&self, last_seen: &mut u64) -> Option<EditorFocusRequest> {
        let req = self.latest.as_ref()?;
        if req.seq == *last_seen {
            return None;
        }
        *last_seen = req.seq;
        Some(req.clone())
    }

    pub fn clear(&mut self) {
        self.latest = None;
    }
}
