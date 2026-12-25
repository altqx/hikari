use crate::line_details::{HeldDetails, LineDetails};
use crate::records::{Extradata, SourceSpan};
use crate::time::{DocumentTime, IntField, TimeField};
use std::borrow::{Borrow, Cow};
use std::ops::Deref;
use std::sync::{Arc, LazyLock};

static DEFAULT_STYLE: LazyLock<Arc<[u8]>> = LazyLock::new(|| Arc::from(&b"Default"[..]));

/// Interned/shared byte string (16 B inline, zero allocation for empty or `"Default"`).
#[derive(Clone, Default)]
pub struct SharedBytes(Option<Arc<[u8]>>);

impl SharedBytes {
    #[inline]
    pub const fn empty() -> Self {
        Self(None)
    }

    #[inline]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            Self(None)
        } else if bytes == b"Default" {
            Self(Some(Arc::clone(&DEFAULT_STYLE)))
        } else {
            Self(Some(Arc::from(bytes)))
        }
    }

    #[inline]
    pub fn from_arc(arc: Arc<[u8]>) -> Self {
        if arc.is_empty() {
            Self(None)
        } else {
            Self(Some(arc))
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        self.0.as_deref().unwrap_or(&[])
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    #[inline]
    pub fn heap_bytes(&self) -> usize {
        match &self.0 {
            Some(arc) if Arc::strong_count(arc) == 1 => arc.len(),
            _ => 0,
        }
    }
}

impl Deref for SharedBytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl AsRef<[u8]> for SharedBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl Borrow<[u8]> for SharedBytes {
    #[inline]
    fn borrow(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::fmt::Debug for SharedBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_slice(), f)
    }
}

impl PartialEq for SharedBytes {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.as_ref() == b.as_ref(),
            _ => false,
        }
    }
}

impl Eq for SharedBytes {}

impl PartialOrd for SharedBytes {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SharedBytes {
    #[inline]
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_slice().cmp(other.as_slice())
    }
}

impl std::hash::Hash for SharedBytes {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl PartialEq<[u8]> for SharedBytes {
    #[inline]
    fn eq(&self, other: &[u8]) -> bool {
        self.as_slice() == other
    }
}

impl PartialEq<&[u8]> for SharedBytes {
    #[inline]
    fn eq(&self, other: &&[u8]) -> bool {
        self.as_slice() == *other
    }
}

impl<const N: usize> PartialEq<[u8; N]> for SharedBytes {
    #[inline]
    fn eq(&self, other: &[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<&[u8; N]> for SharedBytes {
    #[inline]
    fn eq(&self, other: &&[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<Vec<u8>> for SharedBytes {
    #[inline]
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<SharedBytes> for Vec<u8> {
    #[inline]
    fn eq(&self, other: &SharedBytes) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<SharedBytes> for &[u8] {
    #[inline]
    fn eq(&self, other: &SharedBytes) -> bool {
        *self == other.as_slice()
    }
}

impl From<&[u8]> for SharedBytes {
    #[inline]
    fn from(bytes: &[u8]) -> Self {
        Self::from_bytes(bytes)
    }
}

impl<const N: usize> From<&[u8; N]> for SharedBytes {
    #[inline]
    fn from(bytes: &[u8; N]) -> Self {
        Self::from_bytes(bytes)
    }
}

impl From<Vec<u8>> for SharedBytes {
    #[inline]
    fn from(vec: Vec<u8>) -> Self {
        if vec.is_empty() {
            Self(None)
        } else if vec.as_slice() == b"Default" {
            Self(Some(Arc::clone(&DEFAULT_STYLE)))
        } else {
            Self(Some(Arc::from(vec)))
        }
    }
}

impl From<&str> for SharedBytes {
    #[inline]
    fn from(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl From<String> for SharedBytes {
    #[inline]
    fn from(s: String) -> Self {
        Self::from(s.into_bytes())
    }
}

impl From<Arc<[u8]>> for SharedBytes {
    #[inline]
    fn from(arc: Arc<[u8]>) -> Self {
        Self::from_arc(arc)
    }
}

impl From<Box<[u8]>> for SharedBytes {
    #[inline]
    fn from(boxed: Box<[u8]>) -> Self {
        if boxed.is_empty() {
            Self(None)
        } else if boxed.as_ref() == b"Default" {
            Self(Some(Arc::clone(&DEFAULT_STYLE)))
        } else {
            Self(Some(Arc::from(boxed)))
        }
    }
}

impl From<SharedBytes> for Vec<u8> {
    #[inline]
    fn from(bytes: SharedBytes) -> Self {
        bytes.as_slice().to_vec()
    }
}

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

/// Rarely-populated [`Line`] fields split out of the hot struct body behind `Option<Box<LineRare>>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineRare {
    pub outer_groups: Vec<GroupMarker>,
    pub cue_number: Option<Vec<u8>>,
    pub start_frame: Option<i64>,
    pub end_frame: Option<i64>,
    pub original_span: Option<SourceSpan>,
    pub translation: Vec<u8>,
    pub generated_from: LineId,
    pub extradata_ids: Vec<u32>,
    pub extra: Vec<Extradata>,
}

static EMPTY_RARE: LineRare = LineRare {
    outer_groups: Vec::new(),
    cue_number: None,
    start_frame: None,
    end_frame: None,
    original_span: None,
    translation: Vec::new(),
    generated_from: LineId(0),
    extradata_ids: Vec::new(),
    extra: Vec::new(),
};

impl LineRare {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.outer_groups.is_empty()
            && self.cue_number.is_none()
            && self.start_frame.is_none()
            && self.end_frame.is_none()
            && self.original_span.is_none()
            && self.translation.is_empty()
            && self.generated_from.0 == 0
            && self.extradata_ids.is_empty()
            && self.extra.is_empty()
    }

    pub fn heap_bytes(&self) -> usize {
        let cue = self.cue_number.as_ref().map_or(0, Vec::capacity);
        let extra = self
            .extra
            .iter()
            .map(|e| e.key.capacity() + e.value.capacity())
            .sum::<usize>();
        std::mem::size_of::<Self>()
            + self.outer_groups.capacity() * std::mem::size_of::<GroupMarker>()
            + cue
            + self.translation.capacity()
            + self.extradata_ids.capacity() * std::mem::size_of::<u32>()
            + extra
    }
}

/// The Rust Line payload. Its fields and their meaning are those of the C++ `core::LineRecord`.
#[derive(Debug, Clone, Default)]
pub struct Line {
    pub id: LineId,
    pub comment: bool,
    pub unparsed: bool,
    pub layer: IntField,
    pub start: TimeField,
    pub end: TimeField,
    pub style: SharedBytes,
    pub actor: Vec<u8>,
    pub bookmark: bool,
    pub visibility: LineVisibility,
    pub group: GroupMarker,
    pub margin_left: IntField,
    pub margin_right: IntField,
    pub margin_vertical: IntField,
    pub effect: Vec<u8>,
    pub text: Vec<u8>,
    pub span: SourceSpan,
    pub edited: bool,
    pub inserted: bool,
    pub unconfirmed: bool,
    pub change_version: u64,
    pub details: HeldDetails,
    pub rare: Option<Box<LineRare>>,
}

impl PartialEq for Line {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.comment == other.comment
            && self.unparsed == other.unparsed
            && self.layer == other.layer
            && self.start == other.start
            && self.end == other.end
            && self.style == other.style
            && self.actor == other.actor
            && self.bookmark == other.bookmark
            && self.visibility == other.visibility
            && self.group == other.group
            && self.margin_left == other.margin_left
            && self.margin_right == other.margin_right
            && self.margin_vertical == other.margin_vertical
            && self.effect == other.effect
            && self.text == other.text
            && self.span == other.span
            && self.edited == other.edited
            && self.inserted == other.inserted
            && self.unconfirmed == other.unconfirmed
            && self.change_version == other.change_version
            && self.details == other.details
            && self.rare_or_empty() == other.rare_or_empty()
    }
}

impl Eq for Line {}

impl Line {
    #[inline]
    fn rare_or_empty(&self) -> &LineRare {
        self.rare.as_deref().unwrap_or(&EMPTY_RARE)
    }

    #[inline]
    pub fn has_rare(&self) -> bool {
        self.rare.is_some()
    }

    #[inline]
    pub fn rare(&self) -> Option<&LineRare> {
        self.rare.as_deref()
    }

    #[inline]
    fn rare_mut(&mut self) -> &mut LineRare {
        self.rare
            .get_or_insert_with(|| Box::new(LineRare::default()))
    }

    #[inline]
    fn compact_rare(&mut self) {
        if self.rare.as_deref().is_some_and(LineRare::is_empty) {
            self.rare = None;
        }
    }

    #[inline]
    pub fn outer_groups(&self) -> &[GroupMarker] {
        &self.rare_or_empty().outer_groups
    }

    pub fn set_outer_groups(&mut self, groups: Vec<GroupMarker>) {
        if groups.is_empty() {
            if let Some(rare) = self.rare.as_deref_mut() {
                rare.outer_groups.clear();
                self.compact_rare();
            }
        } else {
            self.rare_mut().outer_groups = groups;
        }
    }

    #[inline]
    pub fn cue_number(&self) -> Option<&[u8]> {
        self.rare_or_empty().cue_number.as_deref()
    }

    pub fn set_cue_number(&mut self, cue: Option<Vec<u8>>) {
        if cue.is_none() {
            if let Some(rare) = self.rare.as_deref_mut() {
                rare.cue_number = None;
                self.compact_rare();
            }
        } else {
            self.rare_mut().cue_number = cue;
        }
    }

    #[inline]
    pub fn start_frame(&self) -> Option<i64> {
        self.rare_or_empty().start_frame
    }

    pub fn set_start_frame(&mut self, frame: Option<i64>) {
        if frame.is_none() {
            if let Some(rare) = self.rare.as_deref_mut() {
                rare.start_frame = None;
                self.compact_rare();
            }
        } else {
            self.rare_mut().start_frame = frame;
        }
    }

    #[inline]
    pub fn end_frame(&self) -> Option<i64> {
        self.rare_or_empty().end_frame
    }

    pub fn set_end_frame(&mut self, frame: Option<i64>) {
        if frame.is_none() {
            if let Some(rare) = self.rare.as_deref_mut() {
                rare.end_frame = None;
                self.compact_rare();
            }
        } else {
            self.rare_mut().end_frame = frame;
        }
    }

    #[inline]
    pub fn original_span(&self) -> Option<SourceSpan> {
        self.rare_or_empty().original_span
    }

    pub fn set_original_span(&mut self, span: Option<SourceSpan>) {
        if span.is_none() {
            if let Some(rare) = self.rare.as_deref_mut() {
                rare.original_span = None;
                self.compact_rare();
            }
        } else {
            self.rare_mut().original_span = span;
        }
    }

    #[inline]
    pub fn translation(&self) -> &[u8] {
        &self.rare_or_empty().translation
    }

    pub fn set_translation(&mut self, translation: Vec<u8>) {
        if translation.is_empty() {
            self.clear_translation();
        } else {
            self.rare_mut().translation = translation;
        }
    }

    pub fn edit_translation<R>(&mut self, f: impl FnOnce(&mut Vec<u8>) -> R) -> R {
        let out = f(&mut self.rare_mut().translation);
        self.compact_rare();
        out
    }

    pub fn take_translation(&mut self) -> Vec<u8> {
        let Some(rare) = self.rare.as_deref_mut() else {
            return Vec::new();
        };
        let out = std::mem::take(&mut rare.translation);
        self.compact_rare();
        out
    }

    pub fn clear_translation(&mut self) {
        if let Some(rare) = self.rare.as_deref_mut() {
            rare.translation.clear();
            self.compact_rare();
        }
    }

    #[inline]
    pub fn generated_from(&self) -> LineId {
        self.rare_or_empty().generated_from
    }

    pub fn set_generated_from(&mut self, id: LineId) {
        if id.0 == 0 {
            if let Some(rare) = self.rare.as_deref_mut() {
                rare.generated_from = LineId(0);
                self.compact_rare();
            }
        } else {
            self.rare_mut().generated_from = id;
        }
    }

    #[inline]
    pub fn extradata_ids(&self) -> &[u32] {
        &self.rare_or_empty().extradata_ids
    }

    pub fn set_extradata_ids(&mut self, ids: Vec<u32>) {
        if ids.is_empty() {
            self.clear_extradata_ids();
        } else {
            self.rare_mut().extradata_ids = ids;
        }
    }

    pub fn take_extradata_ids(&mut self) -> Vec<u32> {
        let Some(rare) = self.rare.as_deref_mut() else {
            return Vec::new();
        };
        let out = std::mem::take(&mut rare.extradata_ids);
        self.compact_rare();
        out
    }

    pub fn clear_extradata_ids(&mut self) {
        if let Some(rare) = self.rare.as_deref_mut() {
            rare.extradata_ids.clear();
            self.compact_rare();
        }
    }

    #[inline]
    pub fn extra(&self) -> &[Extradata] {
        &self.rare_or_empty().extra
    }

    pub fn set_extra(&mut self, extra: Vec<Extradata>) {
        if extra.is_empty() {
            self.clear_extra();
        } else {
            self.rare_mut().extra = extra;
        }
    }

    pub fn edit_extra<R>(&mut self, f: impl FnOnce(&mut Vec<Extradata>) -> R) -> R {
        let out = f(&mut self.rare_mut().extra);
        self.compact_rare();
        out
    }

    pub fn clear_extra(&mut self) {
        if let Some(rare) = self.rare.as_deref_mut() {
            rare.extra.clear();
            self.compact_rare();
        }
    }

    #[inline]
    pub fn with_translation(mut self, translation: Vec<u8>) -> Self {
        self.set_translation(translation);
        self
    }

    #[inline]
    pub fn with_generated_from(mut self, id: LineId) -> Self {
        self.set_generated_from(id);
        self
    }

    #[inline]
    pub fn with_cue_number(mut self, cue: Option<Vec<u8>>) -> Self {
        self.set_cue_number(cue);
        self
    }

    #[inline]
    pub fn with_frames(mut self, start_frame: Option<i64>, end_frame: Option<i64>) -> Self {
        self.set_start_frame(start_frame);
        self.set_end_frame(end_frame);
        self
    }

    #[inline]
    pub fn with_extra(mut self, extra: Vec<Extradata>) -> Self {
        self.set_extra(extra);
        self
    }

    /// As the C++ `setGroupMarkers`: the innermost membership becomes `group`, the rest `outer_groups`.
    pub fn set_group_markers(&mut self, mut memberships: Vec<GroupMarker>, description: bool) {
        let was_grouped = self.group != GroupMarker::None;
        let closed = memberships.contains(&GroupMarker::Closed);
        self.group = if description {
            GroupMarker::Description
        } else {
            memberships.pop().unwrap_or(GroupMarker::None)
        };
        self.set_outer_groups(memberships);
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
        self.outer_groups().len() + usize::from(member)
    }

    /// Who speaks the Line: its Actor, unless its details name someone else.
    pub fn speaker(&self) -> Cow<'_, str> {
        match &self.details.speaker {
            Some(speaker) => Cow::Borrowed(speaker),
            None => String::from_utf8_lossy(&self.actor),
        }
    }

    pub fn is_in_closed_group(&self) -> bool {
        self.group == GroupMarker::Closed || self.outer_groups().contains(&GroupMarker::Closed)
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
        let rare = self.rare_or_empty();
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
            original_span: rare.original_span,
            translation: &rare.translation,
            unconfirmed: self.unconfirmed,
            extradata_ids: &rare.extradata_ids,
            start_frame: rare.start_frame,
            end_frame: rare.end_frame,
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
        if self.edited || self.inserted || self.unconfirmed {
            return false;
        }
        match self.rare.as_deref() {
            None => true,
            Some(rare) => {
                rare.original_span.is_none()
                    && rare.translation.is_empty()
                    && rare.extradata_ids.is_empty()
                    && rare.extra.is_empty()
            }
        }
    }

    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker> {
        self.outer_groups().iter().copied()
    }

    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.extra()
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
        <Line as LineFields>::outer_groups(self)
    }

    #[inline]
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        <Line as LineFields>::extra(self)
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
        <Line as LineFields>::outer_groups(self)
    }

    #[inline]
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        <Line as LineFields>::extra(self)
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

    #[inline]
    pub fn outer_groups(&self) -> &[GroupMarker] {
        Line::outer_groups(&self.line)
    }

    #[inline]
    pub fn extra(&self) -> &[Extradata] {
        Line::extra(&self.line)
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
        <Line as LineFields>::outer_groups(&self.line)
    }

    #[inline]
    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        <Line as LineFields>::extra(&self.line)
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

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<crate::time::CompactLexeme>() == 16);
    assert!(std::mem::size_of::<IntField>() == 24);
    assert!(std::mem::size_of::<TimeField>() == 24);
    assert!(std::mem::size_of::<SharedBytes>() == 16);
    assert!(std::mem::size_of::<Line>() <= 296);
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::CompactLexeme;

    #[test]
    fn line_rare_compaction_and_equality() {
        let mut a = Line::default();
        let b = Line::default();
        assert!(a.rare().is_none());
        assert_eq!(a, b);

        a.set_translation(Vec::new());
        a.set_start_frame(None);
        a.set_generated_from(LineId(0));
        assert!(a.rare().is_none());

        a.set_translation(b"hello".to_vec());
        a.set_start_frame(Some(42));
        a.set_cue_number(Some(b"7".to_vec()));
        assert!(a.rare().is_some());
        assert_ne!(a, b);
        assert_eq!(a.translation(), b"hello");
        assert_eq!(a.start_frame(), Some(42));
        assert_eq!(a.cue_number(), Some(b"7".as_slice()));

        a.clear_translation();
        a.set_start_frame(None);
        a.set_cue_number(None);
        assert!(!a.has_rare());
        assert_eq!(a, b);

        a.edit_translation(|t| {
            let _ = t.len();
        });
        assert!(!a.has_rare());
        a.edit_translation(|t| t.extend_from_slice(b"temp"));
        assert!(a.has_rare());
        assert_eq!(a.take_translation(), b"temp");
        assert!(!a.has_rare());
        assert!(a.take_translation().is_empty());
        assert!(!a.has_rare());

        a.edit_extra(|extra| {
            extra.push(Extradata {
                key: b"k".to_vec(),
                value: b"v".to_vec(),
            });
        });
        assert!(a.has_rare());
        a.edit_extra(Vec::clear);
        assert!(!a.has_rare());

        let mut uncompacted = Line::default();
        let _ = uncompacted.rare_mut();
        assert!(uncompacted.has_rare());
        assert_eq!(uncompacted, b);
        assert!(uncompacted.is_plain());
    }

    #[test]
    fn compact_lexeme_inline_and_heap_roundtrips() {
        for sample in [
            b"".as_slice(),
            b"0",
            b"00",
            b" +42 ",
            b"-2147483648",
            b"0:01:23.45",
            b"00:00:04,000",
            b"99999:59:59.99",
            b"\xff\xfe00\x80",
        ] {
            let lex = CompactLexeme::from_bytes(sample);
            assert!(lex.is_inline(), "expected inline for {sample:?}");
            assert_eq!(lex.heap_bytes(), 0);
            assert_eq!(lex.as_slice(), sample);
        }

        let long = b"   000000:01:23.456789   ";
        let lex = CompactLexeme::from_bytes(long.as_slice());
        assert!(!lex.is_inline());
        assert!(lex.heap_bytes() > 0);
        assert_eq!(lex.as_slice(), long.as_slice());

        let non_utf8_long = b"\xff\xfe\x80\x8100000000000000\xfa";
        let lex_raw = CompactLexeme::from_bytes(non_utf8_long.as_slice());
        assert!(!lex_raw.is_inline());
        assert_eq!(lex_raw.as_slice(), non_utf8_long.as_slice());

        let canonical_int = IntField::canonical(-7);
        assert!(canonical_int.lexeme.is_inline());
        assert_eq!(canonical_int.lexeme, b"-7");
        assert_eq!(canonical_int.value, -7);

        let min_int = IntField::canonical(i64::MIN);
        assert!(!min_int.lexeme.is_inline());
        assert_eq!(min_int.lexeme, b"-9223372036854775808");
        assert_eq!(min_int.value, i64::MIN);

        let canonical_time = TimeField::canonical(83_450);
        assert!(canonical_time.lexeme.is_inline());
        assert_eq!(canonical_time.lexeme, b"0:01:23.45");
        assert_eq!(
            canonical_time.value,
            DocumentTime::from_microseconds(83_450_000)
        );

        let negative_time = TimeField::canonical(-1_230);
        assert!(negative_time.lexeme.is_inline());
        assert_eq!(negative_time.lexeme, b"0:00:-1.-23");
        assert_eq!(
            negative_time.value,
            DocumentTime::from_microseconds(-1_230_000)
        );
    }

    #[test]
    fn shared_bytes_interns_default_and_empty() {
        let empty = SharedBytes::from_bytes(b"");
        assert!(empty.is_empty());
        assert_eq!(empty.heap_bytes(), 0);

        let a = SharedBytes::from_bytes(b"Default");
        let b = SharedBytes::from(b"Default".to_vec());
        assert_eq!(a, b"Default");
        assert_eq!(a, b);
        assert_eq!(a.heap_bytes(), 0);
    }
}
