use crate::records::{Extradata, SourceSpan};
use crate::time::{IntField, TimeField};

/// Unique within one Document's lifetime; never a row number and never saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineId(pub u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineVisibility {
    #[default]
    Visible,
    Hidden,
    VisibleBlock,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GroupMarker {
    #[default]
    None,
    Description,
    Opened,
    Closed,
}

/// The Rust Line payload. Its fields and their meaning are those of the C++ `core::LineRecord`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub id: LineId,
    pub comment: bool,
    pub unparsed: bool,
    pub layer: IntField,
    pub start: TimeField,
    pub end: TimeField,
    pub style: Vec<u8>,
    pub actor: Vec<u8>,
    pub bookmark: bool,
    pub visibility: LineVisibility,
    pub group: GroupMarker,
    pub outer_groups: Vec<GroupMarker>,
    pub margin_left: IntField,
    pub margin_right: IntField,
    pub margin_vertical: IntField,
    pub effect: Vec<u8>,
    pub text: Vec<u8>,
    pub span: SourceSpan,
    pub edited: bool,
    pub inserted: bool,
    pub cue_number: Option<Vec<u8>>,
    pub start_frame: Option<i64>,
    pub end_frame: Option<i64>,
    pub original_span: Option<SourceSpan>,
    pub translation: Vec<u8>,
    pub unconfirmed: bool,
    pub change_version: u64,
    pub generated_from: LineId,
    pub extradata_ids: Vec<u32>,
    pub extra: Vec<Extradata>,
}

impl Line {
    /// As the C++ `setGroupMarkers`: the innermost membership becomes `group`, the rest `outer_groups`.
    pub fn set_group_markers(&mut self, mut memberships: Vec<GroupMarker>, description: bool) {
        let was_grouped = self.group != GroupMarker::None;
        let closed = memberships.contains(&GroupMarker::Closed);
        self.group = if description {
            GroupMarker::Description
        } else {
            memberships.pop().unwrap_or(GroupMarker::None)
        };
        self.outer_groups = memberships;
        if self.group != GroupMarker::None {
            self.visibility = if closed { LineVisibility::Hidden } else { LineVisibility::Visible };
        } else if was_grouped && self.visibility == LineVisibility::Hidden {
            self.visibility = LineVisibility::Visible;
        }
    }
}
