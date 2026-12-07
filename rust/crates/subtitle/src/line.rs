use crate::records::{Extradata, SourceSpan};
use crate::time::{DocumentTime, IntField, TimeField};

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
            self.visibility = if closed {
                LineVisibility::Hidden
            } else {
                LineVisibility::Visible
            };
        } else if was_grouped && self.visibility == LineVisibility::Hidden {
            self.visibility = LineVisibility::Visible;
        }
    }
}

/// The fields a writer reads, borrowed. A writer may swap fields, as when it writes a TLMode original.
#[derive(Debug, Clone, Copy)]
pub struct LineView<'a> {
    pub id: LineId,
    pub comment: bool,
    pub layer: i64,
    pub start: DocumentTime,
    pub end: DocumentTime,
    pub style: &'a [u8],
    pub actor: &'a [u8],
    pub bookmark: bool,
    pub visibility: LineVisibility,
    pub group: GroupMarker,
    pub margin_left: i64,
    pub margin_right: i64,
    pub margin_vertical: i64,
    pub effect: &'a [u8],
    pub text: &'a [u8],
    pub span: SourceSpan,
    pub edited: bool,
    pub inserted: bool,
    pub original_span: Option<SourceSpan>,
    pub translation: &'a [u8],
    pub unconfirmed: bool,
    pub extradata_ids: &'a [u32],
}

/// Read access to a Line payload, so one writer serves the Rust [`Line`] and the C++ `LineRecord`.
pub trait LineFields {
    fn view(&self) -> LineView<'_>;
    /// The enclosing groups' markers, outermost first.
    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker>;
    /// The `[Aegisub Extradata]` values the Line carries, as (key, value), in order.
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])>;
}

impl LineFields for Line {
    fn view(&self) -> LineView<'_> {
        LineView {
            id: self.id,
            comment: self.comment,
            layer: self.layer.value,
            start: self.start.value,
            end: self.end.value,
            style: &self.style,
            actor: &self.actor,
            bookmark: self.bookmark,
            visibility: self.visibility,
            group: self.group,
            margin_left: self.margin_left.value,
            margin_right: self.margin_right.value,
            margin_vertical: self.margin_vertical.value,
            effect: &self.effect,
            text: &self.text,
            span: self.span,
            edited: self.edited,
            inserted: self.inserted,
            original_span: self.original_span,
            translation: &self.translation,
            unconfirmed: self.unconfirmed,
            extradata_ids: &self.extradata_ids,
        }
    }

    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker> {
        self.outer_groups.iter().copied()
    }

    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.extra
            .iter()
            .map(|e| (e.key.as_slice(), e.value.as_slice()))
    }
}
