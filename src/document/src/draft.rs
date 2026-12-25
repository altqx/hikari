use hikari_subtitle::{DetailsChange, DocumentTime, Extradata, Line};

pub const MARGIN_MAX: i64 = 9999;

/// How committing an invalid draft behaves: `Block` refuses it; `Legacy` clamps margins and fixes End on leave.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InvalidCommitPolicy {
    #[default]
    Block,
    Legacy,
}

/// Validation problem preventing an immediate draft commit under `InvalidCommitPolicy::Block`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftProblem {
    EndBeforeStart,
    MarginOutOfRange,
}

/// Pending field edits on the active draft; unset fields keep the committed line's value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftChange {
    pub text: Option<Vec<u8>>,
    pub translation: Option<Vec<u8>>,
    pub start: Option<DocumentTime>,
    pub end: Option<DocumentTime>,
    pub margin_left: Option<i64>,
    pub margin_right: Option<i64>,
    pub margin_vertical: Option<i64>,
    pub comment: Option<bool>,
    pub layer: Option<i64>,
    pub style: Option<Vec<u8>>,
    pub actor: Option<Vec<u8>>,
    pub effect: Option<Vec<u8>>,
    pub start_frame: Option<Option<i64>>,
    pub end_frame: Option<Option<i64>>,
    pub extra: Option<Vec<Extradata>>,
    pub details: DetailsChange,
    pub translation_carried: bool,
    pub restores_provenance: bool,
}

/// What a draft changes in its line's texts; unset fields keep the committed line's value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftTexts {
    pub text: Option<Vec<u8>>,
    pub translation: Option<Vec<u8>>,
    pub translation_carried: bool,
    pub extra: Option<Vec<Extradata>>,
}

impl DraftTexts {
    pub(crate) fn of(change: &DraftChange) -> Self {
        Self {
            text: change.text.clone(),
            translation: change.translation.clone(),
            translation_carried: change.translation_carried,
            extra: change.extra.clone(),
        }
    }
}

/// Whether the user-editable fields of two lines are equal (ignoring ids, spans and change marks).
pub fn same_line_fields(a: &Line, b: &Line) -> bool {
    a.text == b.text
        && a.translation() == b.translation()
        && a.start.value == b.start.value
        && a.end.value == b.end.value
        && a.margin_left.value == b.margin_left.value
        && a.margin_right.value == b.margin_right.value
        && a.margin_vertical.value == b.margin_vertical.value
        && a.comment == b.comment
        && a.layer.value == b.layer.value
        && a.style == b.style
        && a.actor == b.actor
        && a.effect == b.effect
        && a.start_frame() == b.start_frame()
        && a.end_frame() == b.end_frame()
        && a.extra() == b.extra()
        && a.details == b.details
}

pub(crate) fn merge(into: &mut DraftChange, change: &DraftChange) {
    if let Some(ref v) = change.text {
        into.text = Some(v.clone());
    }
    if let Some(ref v) = change.translation {
        into.translation_carried = if change.restores_provenance {
            change.translation_carried
        } else {
            change.translation_carried && (into.translation.is_none() || into.translation_carried)
        };
        into.translation = Some(v.clone());
    }
    if let Some(v) = change.start {
        into.start = Some(v);
    }
    if let Some(v) = change.end {
        into.end = Some(v);
    }
    if let Some(v) = change.margin_left {
        into.margin_left = Some(v);
    }
    if let Some(v) = change.margin_right {
        into.margin_right = Some(v);
    }
    if let Some(v) = change.margin_vertical {
        into.margin_vertical = Some(v);
    }
    if let Some(v) = change.comment {
        into.comment = Some(v);
    }
    if let Some(v) = change.layer {
        into.layer = Some(v);
    }
    if let Some(ref v) = change.style {
        into.style = Some(v.clone());
    }
    if let Some(ref v) = change.actor {
        into.actor = Some(v.clone());
    }
    if let Some(ref v) = change.effect {
        into.effect = Some(v.clone());
    }
    if let Some(v) = change.start_frame {
        into.start_frame = Some(v);
    }
    if let Some(v) = change.end_frame {
        into.end_frame = Some(v);
    }
    if let Some(ref v) = change.extra {
        into.extra = Some(v.clone());
    }
    into.details.merge(&change.details);
}

pub(crate) fn unmark(own: &mut DraftChange, change: &DraftChange, before: &DraftChange) {
    if change.text.is_some() && change.text != before.text {
        own.text = None;
    }
    if change.translation.is_some() && change.translation != before.translation {
        own.translation = None;
    }
    if change.start.is_some() && change.start != before.start {
        own.start = None;
    }
    if change.end.is_some() && change.end != before.end {
        own.end = None;
    }
    if change.margin_left.is_some() && change.margin_left != before.margin_left {
        own.margin_left = None;
    }
    if change.margin_right.is_some() && change.margin_right != before.margin_right {
        own.margin_right = None;
    }
    if change.margin_vertical.is_some() && change.margin_vertical != before.margin_vertical {
        own.margin_vertical = None;
    }
    if change.comment.is_some() && change.comment != before.comment {
        own.comment = None;
    }
    if change.layer.is_some() && change.layer != before.layer {
        own.layer = None;
    }
    if change.style.is_some() && change.style != before.style {
        own.style = None;
    }
    if change.actor.is_some() && change.actor != before.actor {
        own.actor = None;
    }
    if change.effect.is_some() && change.effect != before.effect {
        own.effect = None;
    }
    if change.start_frame.is_some() && change.start_frame != before.start_frame {
        own.start_frame = None;
    }
    if change.end_frame.is_some() && change.end_frame != before.end_frame {
        own.end_frame = None;
    }
    if change.extra.is_some() && change.extra != before.extra {
        own.extra = None;
    }
    own.details = own.details.without(&change.details);
}

pub(crate) fn apply(line: &mut Line, change: &DraftChange) {
    if let Some(ref v) = change.text {
        line.text = v.clone();
    }
    if let Some(ref v) = change.translation {
        line.set_translation(v.clone());
    }
    if let Some(v) = change.start {
        line.start.value = v;
    }
    if let Some(v) = change.end {
        line.end.value = v;
    }
    if let Some(v) = change.margin_left {
        line.margin_left.value = v;
    }
    if let Some(v) = change.margin_right {
        line.margin_right.value = v;
    }
    if let Some(v) = change.margin_vertical {
        line.margin_vertical.value = v;
    }
    if let Some(v) = change.comment {
        line.comment = v;
    }
    if let Some(v) = change.layer {
        line.layer.value = v;
    }
    if let Some(ref v) = change.style {
        line.style = v.as_slice().into();
    }
    if let Some(ref v) = change.actor {
        line.actor = v.clone();
    }
    if let Some(ref v) = change.effect {
        line.effect = v.clone();
    }
    if let Some(v) = change.start_frame {
        line.set_start_frame(v);
    }
    if let Some(v) = change.end_frame {
        line.set_end_frame(v);
    }
    if let Some(ref v) = change.extra {
        line.set_extra(v.clone());
    }
    change.details.apply(&mut line.details);
}

pub(crate) fn apply_owned(line: &mut Line, change: DraftChange) {
    if let Some(v) = change.text {
        line.text = v;
    }
    if let Some(v) = change.translation {
        line.set_translation(v);
    }
    if let Some(v) = change.start {
        line.start.value = v;
    }
    if let Some(v) = change.end {
        line.end.value = v;
    }
    if let Some(v) = change.margin_left {
        line.margin_left.value = v;
    }
    if let Some(v) = change.margin_right {
        line.margin_right.value = v;
    }
    if let Some(v) = change.margin_vertical {
        line.margin_vertical.value = v;
    }
    if let Some(v) = change.comment {
        line.comment = v;
    }
    if let Some(v) = change.layer {
        line.layer.value = v;
    }
    if let Some(v) = change.style {
        line.style = v.into();
    }
    if let Some(v) = change.actor {
        line.actor = v;
    }
    if let Some(v) = change.effect {
        line.effect = v;
    }
    if let Some(v) = change.start_frame {
        line.set_start_frame(v);
    }
    if let Some(v) = change.end_frame {
        line.set_end_frame(v);
    }
    if let Some(v) = change.extra {
        line.set_extra(v);
    }
    change.details.apply(&mut line.details);
}

pub(crate) fn problem_of(line: &Line) -> Option<DraftProblem> {
    for margin in [
        line.margin_left.value,
        line.margin_right.value,
        line.margin_vertical.value,
    ] {
        if !(0..=MARGIN_MAX).contains(&margin) {
            return Some(DraftProblem::MarginOutOfRange);
        }
    }
    if line.end.value < line.start.value {
        return Some(DraftProblem::EndBeforeStart);
    }
    None
}

pub(crate) fn problem_of_change(line: &Line, change: &DraftChange) -> Option<DraftProblem> {
    let ml = change.margin_left.unwrap_or(line.margin_left.value);
    let mr = change.margin_right.unwrap_or(line.margin_right.value);
    let mv = change.margin_vertical.unwrap_or(line.margin_vertical.value);
    for margin in [ml, mr, mv] {
        if !(0..=MARGIN_MAX).contains(&margin) {
            return Some(DraftProblem::MarginOutOfRange);
        }
    }
    let start = change.start.unwrap_or(line.start.value);
    let end = change.end.unwrap_or(line.end.value);
    if end < start {
        return Some(DraftProblem::EndBeforeStart);
    }
    None
}

pub(crate) fn clamp_margins(line: &mut Line) {
    line.margin_left.value = line.margin_left.value.clamp(0, MARGIN_MAX);
    line.margin_right.value = line.margin_right.value.clamp(0, MARGIN_MAX);
    line.margin_vertical.value = line.margin_vertical.value.clamp(0, MARGIN_MAX);
}
