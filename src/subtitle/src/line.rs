use crate::line_details::{HeldDetails, LineDetails};
use crate::records::{Extradata, SourceSpan};
use crate::time::{DocumentTime, IntField, TimeField};
use std::borrow::{Borrow, Cow};
use std::ops::Deref;
use std::sync::Arc;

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
    pub details: HeldDetails,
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

    /// How many groups the Line is inside. A description isn't inside its own.
    pub fn group_depth(&self) -> usize {
        let member = matches!(self.group, GroupMarker::Opened | GroupMarker::Closed);
        self.outer_groups.len() + usize::from(member)
    }

    /// Who speaks the Line: its Actor, unless its details name someone else.
    pub fn speaker(&self) -> Cow<'_, str> {
        match &self.details.speaker {
            Some(speaker) => Cow::Borrowed(speaker),
            None => String::from_utf8_lossy(&self.actor),
        }
    }

    pub fn is_in_closed_group(&self) -> bool {
        self.group == GroupMarker::Closed || self.outer_groups.contains(&GroupMarker::Closed)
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
    pub start_frame: Option<i64>,
    pub end_frame: Option<i64>,
    pub details: &'a LineDetails,
}

/// Read access to a Line payload, so one writer serves the Rust [`Line`] and the C++ `LineRecord`.
pub trait LineFields {
    fn view(&self) -> LineView<'_>;
    /// The enclosing groups' markers, outermost first.
    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker>;
    /// The `[Aegisub Extradata]` values the Line carries, as (key, value), in order.
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])>;

    fn id(&self) -> LineId {
        self.view().id
    }

    fn span(&self) -> SourceSpan {
        self.view().span
    }

    /// Neither edited nor inserted, with no TLMode original, translation or Unconfirmed mark and no extradata: every
    /// save copies its source bytes as they are.
    fn is_plain(&self) -> bool {
        let v = self.view();
        !v.edited
            && !v.inserted
            && v.original_span.is_none()
            && v.translation.is_empty()
            && !v.unconfirmed
            && v.extradata_ids.is_empty()
            && self.extra().next().is_none()
    }
}

impl LineFields for Line {
    #[inline]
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
            start_frame: self.start_frame,
            end_frame: self.end_frame,
            details: &self.details,
        }
    }

    #[inline]
    fn id(&self) -> LineId {
        self.id
    }

    #[inline]
    fn span(&self) -> SourceSpan {
        self.span
    }

    #[inline]
    fn is_plain(&self) -> bool {
        !self.edited
            && !self.inserted
            && self.original_span.is_none()
            && self.translation.is_empty()
            && !self.unconfirmed
            && self.extradata_ids.is_empty()
            && self.extra.is_empty()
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

impl LineFields for Box<Line> {
    #[inline]
    fn view(&self) -> LineView<'_> {
        Line::view(self)
    }

    #[inline]
    fn id(&self) -> LineId {
        self.id
    }

    #[inline]
    fn span(&self) -> SourceSpan {
        self.span
    }

    #[inline]
    fn is_plain(&self) -> bool {
        Line::is_plain(self)
    }

    #[inline]
    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker> {
        Line::outer_groups(self)
    }

    #[inline]
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        Line::extra(self)
    }
}

impl LineFields for Arc<Line> {
    #[inline]
    fn view(&self) -> LineView<'_> {
        Line::view(self)
    }

    #[inline]
    fn id(&self) -> LineId {
        self.id
    }

    #[inline]
    fn span(&self) -> SourceSpan {
        self.span
    }

    #[inline]
    fn is_plain(&self) -> bool {
        Line::is_plain(self)
    }

    #[inline]
    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker> {
        Line::outer_groups(self)
    }

    #[inline]
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        Line::extra(self)
    }
}

/// An `Arc<Line>` carrying inline `id`, `span`, and `plain` metadata inside `Record` so index builds and saves avoid
/// pointer chasing on untouched lines.
#[derive(Debug, Clone)]
pub struct SharedLine {
    line: Arc<Line>,
    id: LineId,
    span_offset: usize,
    span_length: usize,
    span_terminator: u8,
    plain: bool,
}

impl SharedLine {
    #[inline]
    pub fn new(line: Line) -> Self {
        Self::from_arc(Arc::new(line))
    }

    #[inline]
    pub fn from_arc(line: Arc<Line>) -> Self {
        let id = line.id;
        let span = line.span;
        let plain = line.is_plain();
        Self {
            line,
            id,
            span_offset: span.offset,
            span_length: span.length,
            span_terminator: span.terminator_length,
            plain,
        }
    }

    #[inline]
    pub fn as_arc(&self) -> &Arc<Line> {
        &self.line
    }

    #[inline]
    pub fn make_mut(&mut self) -> &mut Line {
        Arc::make_mut(&mut self.line)
    }

    /// Recomputes cached inline fields after mutating through [`Self::make_mut`].
    #[inline]
    pub fn refresh_meta(&mut self) {
        self.id = self.line.id;
        self.span_offset = self.line.span.offset;
        self.span_length = self.line.span.length;
        self.span_terminator = self.line.span.terminator_length;
        self.plain = self.line.is_plain();
    }
}

impl From<Line> for SharedLine {
    #[inline]
    fn from(line: Line) -> Self {
        Self::new(line)
    }
}

impl From<Arc<Line>> for SharedLine {
    #[inline]
    fn from(line: Arc<Line>) -> Self {
        Self::from_arc(line)
    }
}

impl Deref for SharedLine {
    type Target = Line;

    #[inline]
    fn deref(&self) -> &Line {
        &self.line
    }
}

impl Borrow<Line> for SharedLine {
    #[inline]
    fn borrow(&self) -> &Line {
        &self.line
    }
}

impl PartialEq for SharedLine {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.line, &other.line) || *self.line == *other.line
    }
}

impl Eq for SharedLine {}

impl LineFields for SharedLine {
    #[inline]
    fn view(&self) -> LineView<'_> {
        Line::view(&self.line)
    }

    #[inline]
    fn id(&self) -> LineId {
        self.id
    }

    #[inline]
    fn span(&self) -> SourceSpan {
        SourceSpan {
            offset: self.span_offset,
            length: self.span_length,
            terminator_length: self.span_terminator,
        }
    }

    #[inline]
    fn is_plain(&self) -> bool {
        self.plain
    }

    #[inline]
    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker> {
        Line::outer_groups(&self.line)
    }

    #[inline]
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        Line::extra(&self.line)
    }
}

/// The fields a user edits and the editor's markers are equal: what makes an undo step count a Line as changed.
pub fn same_line<L: LineFields>(a: &L, b: &L) -> bool {
    let (x, y) = (a.view(), b.view());
    x.text == y.text
        && x.translation == y.translation
        && x.start == y.start
        && x.end == y.end
        && x.margin_left == y.margin_left
        && x.margin_right == y.margin_right
        && x.margin_vertical == y.margin_vertical
        && x.comment == y.comment
        && x.layer == y.layer
        && x.style == y.style
        && x.actor == y.actor
        && x.effect == y.effect
        && x.start_frame == y.start_frame
        && x.end_frame == y.end_frame
        && a.extra().eq(b.extra())
        && x.bookmark == y.bookmark
        && x.visibility == y.visibility
        && x.group == y.group
        && a.outer_groups().eq(b.outer_groups())
        && x.unconfirmed == y.unconfirmed
        && x.details == y.details
}
