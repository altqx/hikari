use hikari_cmath_sys::ExactMaths;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{LegacyTimebase, ShapeClipper, TextMeasurePort};
use hikari_subtitle::{
    Chunked, DocumentParts, DocumentTime, Extradata, Line, LineId, Record, Section, SectionKind,
    Sections, SharedLine,
};

use crate::all_tags_data::AllTagsSetting;
use crate::clipper::HikariShapeClipper;
use crate::gradient;
use crate::script_resolution::{script_resolution, stamp_script_resolution};
use crate::shape_presets::ShapePreset;
use crate::view::{IntRect, PointF, VideoView};
use crate::visual_gradient::{GradientRefusal, KeptGradient};

pub const FAMILY_COUNT: usize = 14;
pub const VALUE_LIMIT: f64 = 1e8;

pub mod keys {
    pub const A: i32 = 0x41;
    pub const LEFT: i32 = 0x0100_0012;
    pub const UP: i32 = 0x0100_0013;
    pub const RIGHT: i32 = 0x0100_0014;
    pub const DOWN: i32 = 0x0100_0015;
    pub const RETURN: i32 = 0x0100_0004;
    pub const ENTER: i32 = 0x0100_0005;
    pub const DELETE: i32 = 0x0100_0007;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(usize)]
pub enum Family {
    Crosshair = 0,
    Position = 1,
    Move = 2,
    Scale = 3,
    RotationZ = 4,
    RotationXY = 5,
    RectangleClip = 6,
    VectorClip = 7,
    Drawing = 8,
    PositionShifter = 9,
    Hydra = 10,
    Perspective = 11,
    Gradient = 12,
    TextOnPath = 13,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FamilyInfo {
    pub family: Family,
    pub icon_role: &'static str,
    pub label_key: &'static str,
    pub history: &'static str,
    pub hotkey: &'static str,
}

static FAMILIES: [FamilyInfo; FAMILY_COUNT] = [
    FamilyInfo {
        family: Family::Crosshair,
        icon_role: "cross",
        label_key: "visual-tool-crosshair",
        history: "Visual positioning tool",
        hotkey: "VIDEO_TOOL_CROSSHAIR",
    },
    FamilyInfo {
        family: Family::Position,
        icon_role: "position",
        label_key: "visual-tool-position",
        history: "Visual positioning tool",
        hotkey: "VIDEO_TOOL_POSITION",
    },
    FamilyInfo {
        family: Family::Move,
        icon_role: "move",
        label_key: "visual-tool-move",
        history: "Visual movement tool",
        hotkey: "VIDEO_TOOL_MOVE",
    },
    FamilyInfo {
        family: Family::Scale,
        icon_role: "scale",
        label_key: "visual-tool-scale",
        history: "Visual scaling tool",
        hotkey: "VIDEO_TOOL_SCALE",
    },
    FamilyInfo {
        family: Family::RotationZ,
        icon_role: "frz",
        label_key: "visual-tool-rotation-z",
        history: "Visual Z-axis rotation tool",
        hotkey: "VIDEO_TOOL_ROTATION_Z",
    },
    FamilyInfo {
        family: Family::RotationXY,
        icon_role: "frxy",
        label_key: "visual-tool-rotation-xy",
        history: "Visual X/Y-axis rotation tool",
        hotkey: "VIDEO_TOOL_ROTATION_XY",
    },
    FamilyInfo {
        family: Family::RectangleClip,
        icon_role: "cliprect",
        label_key: "visual-tool-rectangle-clip",
        history: "Visual rectangular clipping tool",
        hotkey: "VIDEO_TOOL_RECTANGLE_CLIP",
    },
    FamilyInfo {
        family: Family::VectorClip,
        icon_role: "clip",
        label_key: "visual-tool-vector-clip",
        history: "Visual vector clipping tool",
        hotkey: "VIDEO_TOOL_VECTOR_CLIP",
    },
    FamilyInfo {
        family: Family::Drawing,
        icon_role: "drawing",
        label_key: "visual-tool-drawing",
        history: "Visual vector drawing tool",
        hotkey: "VIDEO_TOOL_DRAWING",
    },
    FamilyInfo {
        family: Family::PositionShifter,
        icon_role: "MOVEAll",
        label_key: "visual-tool-position-shifter",
        history: "Visual position adjustment tool",
        hotkey: "VIDEO_TOOL_POSITION_SHIFTER",
    },
    FamilyInfo {
        family: Family::Hydra,
        icon_role: "ALL_TAGS",
        label_key: "visual-tool-hydra",
        history: "Visual Hydra tool",
        hotkey: "VIDEO_TOOL_HYDRA",
    },
    FamilyInfo {
        family: Family::Perspective,
        icon_role: "perspective",
        label_key: "visual-tool-perspective",
        history: "Visual perspective tool",
        hotkey: "VIDEO_TOOL_PERSPECTIVE",
    },
    FamilyInfo {
        family: Family::Gradient,
        icon_role: "gradient",
        label_key: "visual-tool-gradient",
        history: "Gradient",
        hotkey: "VIDEO_TOOL_GRADIENT",
    },
    FamilyInfo {
        family: Family::TextOnPath,
        icon_role: "text-on-path",
        label_key: "visual-tool-text-on-path",
        history: "Text on path",
        hotkey: "VIDEO_TOOL_TEXT_ON_PATH",
    },
];

static RAIL_ORDER: [Family; FAMILY_COUNT] = [
    Family::Crosshair,
    Family::Position,
    Family::Move,
    Family::Scale,
    Family::RotationZ,
    Family::RotationXY,
    Family::Perspective,
    Family::RectangleClip,
    Family::VectorClip,
    Family::Drawing,
    Family::PositionShifter,
    Family::Hydra,
    Family::Gradient,
    Family::TextOnPath,
];

pub fn families() -> &'static [FamilyInfo; FAMILY_COUNT] {
    &FAMILIES
}

pub fn rail_order() -> &'static [Family; FAMILY_COUNT] {
    &RAIL_ORDER
}

pub fn family_info(family: Family) -> &'static FamilyInfo {
    &FAMILIES[family as usize]
}

pub fn family_of_hotkey(symbol: &str) -> Option<Family> {
    FAMILIES
        .iter()
        .find(|info| info.hotkey == symbol)
        .map(|info| info.family)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerKind {
    Enter,
    Leave,
    #[default]
    Move,
    Press,
    Release,
    Wheel,
    DoubleClick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerButton {
    #[default]
    None,
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub kind: PointerKind,
    pub x: i32,
    pub y: i32,
    pub button: PointerButton,
    pub left_down: bool,
    pub right_down: bool,
    pub middle_down: bool,
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    pub wheel_steps: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Key {
    pub key: i32,
    pub release: bool,
    pub auto_repeat: bool,
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
}

pub const fn is_arrow_key(key: i32) -> bool {
    matches!(key, keys::LEFT | keys::RIGHT | keys::UP | keys::DOWN)
}

pub fn nudge_direction(key: &Key, alt: bool) -> Option<PointF> {
    if key.control || (key.alt && !alt) {
        return None;
    }
    match key.key {
        keys::LEFT => Some(PointF::new(-1.0, 0.0)),
        keys::RIGHT => Some(PointF::new(1.0, 0.0)),
        keys::UP => Some(PointF::new(0.0, -1.0)),
        keys::DOWN => Some(PointF::new(0.0, 1.0)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayLine {
    pub from: PointF,
    pub to: PointF,
    pub width: f32,
    pub argb: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayText {
    pub rect: IntRect,
    pub text: String,
    pub argb: u32,
    pub outline: bool,
    pub pixel_size: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayCircle {
    pub centre: PointF,
    pub radius: f32,
    pub argb: u32,
    pub filled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayPolygon {
    pub points: Vec<PointF>,
    pub fill: u32,
    pub border: u32,
    pub more: Vec<Vec<PointF>>,
    pub above: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NamedHandle {
    pub path: Vec<PointF>,
    pub reach: f32,
    pub name: i32,
    pub closed: bool,
    pub filled: bool,
}

impl NamedHandle {
    pub(crate) const fn open(path: Vec<PointF>, reach: f32, name: i32) -> Self {
        Self {
            path,
            reach,
            name,
            closed: false,
            filled: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleColours {
    pub fill: u32,
    pub selected_fill: u32,
    pub border: u32,
}

impl Default for HandleColours {
    fn default() -> Self {
        Self {
            fill: 0xAA12_1150,
            selected_fill: 0xAAFC_E6B1,
            border: 0xFFBB_0000,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub lines: Vec<OverlayLine>,
    pub circles: Vec<OverlayCircle>,
    pub texts: Vec<OverlayText>,
    pub polygons: Vec<OverlayPolygon>,
    pub unit: f32,
    pub handles: HandleColours,
    pub named: Vec<NamedHandle>,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            circles: Vec::new(),
            texts: Vec::new(),
            polygons: Vec::new(),
            unit: 1.0,
            handles: HandleColours::default(),
            named: Vec::new(),
        }
    }
}

impl Overlay {
    pub fn with_handles(handles: HandleColours) -> Self {
        Self {
            handles,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
            && self.circles.is_empty()
            && self.texts.is_empty()
            && self.polygons.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolValue {
    pub name: String,
    pub label: String,
    pub text: String,
    pub editable: bool,
    pub group: String,
    pub unit: String,
    pub step: f64,
    pub swatch: u32,
    pub marked: bool,
    pub icon_role: String,
}

impl Default for ToolValue {
    fn default() -> Self {
        Self {
            name: String::new(),
            label: String::new(),
            text: String::new(),
            editable: false,
            group: String::new(),
            unit: String::new(),
            step: 1.0,
            swatch: 0,
            marked: false,
            icon_role: String::new(),
        }
    }
}

impl ToolValue {
    pub(crate) fn number(name: &str, label: &str, text: String, group: &str) -> Self {
        Self {
            name: name.to_owned(),
            label: label.to_owned(),
            text,
            editable: true,
            group: group.to_owned(),
            ..Self::default()
        }
    }
}

pub fn parse_value(text: &str) -> Option<f64> {
    if !text.is_ascii() {
        return None;
    }
    let trimmed = text.trim_matches(' ');
    let trimmed = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if trimmed.is_empty()
        || trimmed.starts_with(char::is_whitespace)
        || trimmed.ends_with(char::is_whitespace)
    {
        return None;
    }
    let val: f64 = trimmed.parse().ok()?;
    (val.is_finite() && val.abs() <= VALUE_LIMIT).then_some(val)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueEdit {
    #[default]
    Commit,
    Sample,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolOptionKind {
    #[default]
    Toggle,
    Choice,
    Action,
    Switch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolOption {
    pub name: String,
    pub kind: ToolOptionKind,
    pub icon_role: String,
    pub tooltip_key: String,
    pub checked: bool,
    pub enabled: bool,
    pub choices: Vec<String>,
    pub index: i32,
    pub list_ends: bool,
    pub group: String,
    pub searchable: bool,
    pub notes: Vec<String>,
    pub sections: Vec<i32>,
    pub section_names: Vec<String>,
    pub choice_roles: Vec<String>,
    pub after_values: bool,
}

impl Default for ToolOption {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: ToolOptionKind::Toggle,
            icon_role: String::new(),
            tooltip_key: String::new(),
            checked: false,
            enabled: true,
            choices: Vec::new(),
            index: 0,
            list_ends: false,
            group: String::new(),
            searchable: false,
            notes: Vec::new(),
            sections: Vec::new(),
            section_names: Vec::new(),
            choice_roles: Vec::new(),
            after_values: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub index: i32,
    pub curve: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentEdit {
    MakeCurve,
    MakeStraight,
    InsertPoint,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LastChange {
    pub tag: String,
    pub change: i32,
    pub lines: i32,
    pub values: Vec<ToolValue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replacement {
    pub text: Vec<u8>,
    pub start: Option<DocumentTime>,
    pub end: Option<DocumentTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolNotice {
    MoveNeedsLaterFrame,
    CannotMeasureText(String),
    CannotAssignStyleTag { tag: String, value: String },
    CannotReadClipRectangle,
    DoubleMBlocked,
    EmptyDrawingResult,
    GradientProblem(crate::gradient::Problem),
    GradientRefused(GradientRefusal),
    TextOnPathProblem(crate::visual_text_on_path::TextOnPathProblem),
}

fn replace_line(
    document: &mut SubtitleDocument,
    target: LineId,
    copies: &[Replacement],
    mut added: Option<&mut Vec<LineId>>,
) -> bool {
    let Some(source) = document.line(target).map(|l| (**l).clone()) else {
        return false;
    };
    let mut copy = source.clone();
    copy.comment = false;
    let mut after = target;
    for replacement in copies {
        copy.text = replacement.text.clone();
        copy.start.value = replacement.start.unwrap_or(source.start.value);
        copy.end.value = replacement.end.unwrap_or(source.end.value);
        let shared = SharedLine::new(copy.clone());
        let Some(id) = document.insert_line_after(after, &shared) else {
            return false;
        };
        after = id;
        if let Some(ref mut out) = added {
            out.push(id);
        }
    }
    let Some(mut commented) = document.line(target).map(|l| (**l).clone()) else {
        return false;
    };
    commented.comment = true;
    commented.edited = true;
    document.replace_line(SharedLine::new(commented))
}

/// The lines [`Gesture::preview`] last showed, and what it chose them from.
#[derive(Default)]
pub struct PreviewLines {
    sections: Sections<SharedLine>,
    targets: Vec<LineId>,
    time_ms: i64,
    playing: bool,
    shown: Sections<SharedLine>,
}

impl PreviewLines {
    fn fits(
        &self,
        gesture: &Gesture,
        sections: &Sections<SharedLine>,
        time_ms: i64,
        playing: bool,
    ) -> bool {
        self.time_ms == time_ms
            && self.playing == playing
            && self.targets == gesture.targets
            && self.sections.len() == sections.len()
            && std::iter::zip(self.sections.iter(), sections.iter())
                .all(|(kept, now)| Arc::ptr_eq(kept, now))
    }
}

/// Stages line edits during an interactive visual-tool drag/key gesture and commits as one undo step.
#[derive(Clone, Debug)]
pub struct Gesture {
    targets: Vec<LineId>,
    history: Vec<u8>,
    revision: u64,
    before: BTreeMap<LineId, Line>,
    staged: BTreeMap<(LineId, bool), Vec<u8>>,
    staged_extra: BTreeMap<LineId, Vec<Extradata>>,
    replacements: BTreeMap<LineId, Vec<Replacement>>,
}

impl Gesture {
    pub fn begin(
        session: &DocumentSession,
        targets: Vec<LineId>,
        history: impl Into<Vec<u8>>,
    ) -> Result<Self, CommandRefusal> {
        if session.is_protected() {
            return Err(CommandRefusal::Protected);
        }
        if session.is_read_only() {
            return Err(CommandRefusal::ReadOnly);
        }
        if targets.is_empty() {
            return Err(CommandRefusal::Invalid);
        }
        let draft = session.draft_record();
        let mut before = BTreeMap::new();
        for &id in &targets {
            let Some(line) = session.document().line(id) else {
                return Err(CommandRefusal::UnknownLine);
            };
            let record = match &draft {
                Some(d) if d.id == id => d.clone(),
                _ => (**line).clone(),
            };
            before.insert(id, record);
        }
        Ok(Self {
            targets,
            history: history.into(),
            revision: session.revision(),
            before,
            staged: BTreeMap::new(),
            staged_extra: BTreeMap::new(),
            replacements: BTreeMap::new(),
        })
    }

    pub fn targets(&self) -> &[LineId] {
        &self.targets
    }

    pub fn history(&self) -> &[u8] {
        &self.history
    }

    pub fn before(&self, line: LineId) -> Option<&Line> {
        self.before.get(&line)
    }

    pub fn stage(&mut self, line: LineId, text: Vec<u8>, translation: bool) {
        if self.before.contains_key(&line) {
            self.staged.insert((line, translation), text);
        }
    }

    pub fn stage_extradata(&mut self, line: LineId, extra: Vec<Extradata>) {
        if self.before.contains_key(&line) {
            self.staged_extra.insert(line, extra);
        }
    }

    pub fn stage_replacement_texts(&mut self, line: LineId, texts: Vec<Vec<u8>>) {
        let copies = texts
            .into_iter()
            .map(|text| Replacement {
                text,
                start: None,
                end: None,
            })
            .collect();
        self.stage_replacement(line, copies);
    }

    pub fn stage_replacement(&mut self, line: LineId, copies: Vec<Replacement>) {
        if self.before.contains_key(&line) {
            self.replacements.insert(line, copies);
        }
    }

    pub fn has_changes(&self) -> bool {
        !self.staged.is_empty() || !self.staged_extra.is_empty() || !self.replacements.is_empty()
    }

    pub fn changes_any_line(&self) -> bool {
        if !self.replacements.is_empty() {
            return true;
        }
        for (&(id, tl), text) in &self.staged {
            if let Some(line) = self.before.get(&id) {
                let prev = if tl { line.translation() } else { &line.text };
                if prev != text {
                    return true;
                }
            }
        }
        for (&id, extra) in &self.staged_extra {
            if let Some(line) = self.before.get(&id)
                && line.extra() != extra.as_slice()
            {
                return true;
            }
        }
        false
    }

    pub fn staged(&self, line: LineId, translation: bool) -> Option<&[u8]> {
        self.staged.get(&(line, translation)).map(Vec::as_slice)
    }

    pub fn apply_to(&self, document: &mut SubtitleDocument) {
        for (&id, copies) in &self.replacements {
            let _ = replace_line(document, id, copies, None);
        }
        for (&(id, tl), text) in &self.staged {
            if let Some(mut line) = document.line(id).map(|l| (**l).clone()) {
                if tl {
                    line.set_translation(text.clone());
                } else {
                    line.text = text.clone();
                }
                line.edited = true;
                document.replace_line(SharedLine::new(line));
            }
        }
        for (&id, extra) in &self.staged_extra {
            if let Some(mut line) = document.line(id).map(|l| (**l).clone()) {
                line.set_extra(extra.clone());
                line.edited = true;
                document.replace_line(SharedLine::new(line));
            }
        }
    }

    fn lines_shown_at(
        &self,
        sections: &Sections<SharedLine>,
        time_ms: i64,
        playing: bool,
    ) -> Sections<SharedLine> {
        let target_set: Option<BTreeSet<LineId>> =
            (self.targets.len() > 8).then(|| self.targets.iter().copied().collect());
        let is_target = |id: LineId| match &target_set {
            Some(set) => set.contains(&id),
            None => self.targets.contains(&id),
        };
        let keep_line = |line: &Line| {
            let start = line.start.value.microseconds() / 1000;
            let end = line.end.value.microseconds() / 1000;
            if is_target(line.id) {
                playing || (time_ms >= start && time_ms <= end)
            } else {
                (playing && time_ms <= start - 5) || (time_ms >= start - 5 && time_ms < end + 5)
            }
        };
        sections
            .iter()
            .map(|section| {
                if !matches!(
                    section.kind,
                    SectionKind::Events | SectionKind::Unknown | SectionKind::Preamble
                ) {
                    return Arc::clone(section);
                }
                let mut kept = Vec::new();
                let mut dropped_any = false;
                for record in section.records.iter() {
                    match record {
                        Record::Line(line) if !keep_line(line) => {
                            dropped_any = true;
                        }
                        _ => kept.push(record.clone()),
                    }
                }
                if !dropped_any {
                    return Arc::clone(section);
                }
                Arc::new(Section {
                    kind: section.kind,
                    header: section.header.clone(),
                    header_span: section.header_span,
                    records: Chunked::from(kept),
                })
            })
            .collect()
    }

    /// The lines shown at `time_ms` with this gesture's edits. `kept` holds the lines between the
    /// moves of a drag, so that only the first move goes through the whole script.
    pub fn preview(
        &self,
        document: &SubtitleDocument,
        time_ms: i64,
        playing: bool,
        kept: &mut PreviewLines,
    ) -> SubtitleDocument {
        let parts = document.parts();
        if !kept.fits(self, &parts.sections, time_ms, playing) {
            *kept = PreviewLines {
                sections: parts.sections.clone(),
                targets: self.targets.clone(),
                time_ms,
                playing,
                shown: self.lines_shown_at(&parts.sections, time_ms, playing),
            };
        }
        let mut out = SubtitleDocument::new(DocumentParts {
            source: Arc::clone(&parts.source),
            encoding: parts.encoding,
            format: parts.format,
            sections: kept.shown.clone(),
            extradata: parts.extradata.clone(),
            next_line_id: parts.next_line_id,
            frame_rate: parts.frame_rate,
            native: parts.native.clone(),
        });
        self.apply_to(&mut out);
        out
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn apply_commit(&self, document: &mut SubtitleDocument, added: &mut Vec<LineId>) -> bool {
        added.clear();
        let res = script_resolution(document);
        stamp_script_resolution(document, res);
        for (&id, copies) in &self.replacements {
            if !replace_line(document, id, copies, Some(added)) {
                return false;
            }
        }
        for (&(id, tl), text) in &self.staged {
            let Some(mut line) = document.line(id).map(|l| (**l).clone()) else {
                return false;
            };
            if tl {
                line.set_translation(text.clone());
            } else {
                line.text = text.clone();
            }
            line.edited = true;
            if !document.replace_line(SharedLine::new(line)) {
                return false;
            }
        }
        for (&id, extra) in &self.staged_extra {
            let Some(mut line) = document.line(id).map(|l| (**l).clone()) else {
                return false;
            };
            line.set_extra(extra.clone());
            line.edited = true;
            if !document.replace_line(SharedLine::new(line)) {
                return false;
            }
        }
        true
    }

    pub fn commit(&self, session: &mut DocumentSession) -> Result<(), CommandRefusal> {
        if !self.has_changes() {
            return Ok(());
        }
        if session.is_protected() {
            return Err(CommandRefusal::Protected);
        }
        if session.is_read_only() {
            return Err(CommandRefusal::ReadOnly);
        }
        if session.revision() != self.revision {
            return Err(CommandRefusal::StaleRevision);
        }
        let touches: BTreeSet<LineId> = self.targets.iter().copied().collect();
        if let Some(draft_line) = session.draft_line()
            && touches.contains(&draft_line)
        {
            if session.draft_problem().is_some() {
                return Err(CommandRefusal::InvalidDraft);
            }
            if !session.commit_draft() && session.draft_line().is_some() {
                return Err(CommandRefusal::InvalidDraft);
            }
        }
        let mut added = Vec::new();
        let expected_revision = session.revision();
        let res = session.run(Command::new(
            self.history.clone(),
            expected_revision,
            touches,
            false,
            |document| self.apply_commit(document, &mut added),
        ));
        if res.is_ok() && !added.is_empty() {
            let selection = Selection {
                active: Some(added[0]),
                selected: added.iter().copied().collect(),
                anchor: Some(added[0]),
                extent: None,
            };
            session.set_selection(selection);
        }
        res
    }
}

#[derive(Clone, Debug, Default)]
pub struct BatchPicker {
    picked: Vec<LineId>,
}

impl BatchPicker {
    pub fn pick(&mut self, lines: Vec<LineId>) {
        self.picked.clear();
        for id in lines {
            if !self.picked.contains(&id) {
                self.picked.push(id);
            }
        }
    }

    pub fn clear(&mut self) {
        self.picked.clear();
    }

    pub fn picked(&self) -> &[LineId] {
        &self.picked
    }

    pub fn targets(&self, session: &DocumentSession) -> Vec<LineId> {
        let mut out = Vec::new();
        if !self.picked.is_empty() {
            let picked_set: BTreeSet<LineId> = self.picked.iter().copied().collect();
            for line in session.document().lines() {
                let id = line.id;
                if picked_set.contains(&id) {
                    out.push(id);
                }
            }
        }
        if out.is_empty()
            && let Some(active) = session.selection().active
            && session.document().line(active).is_some()
        {
            out.push(active);
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineWarning {
    #[default]
    None,
    NotVisible,
    Comment,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerShape {
    #[default]
    Arrow,
    SizeWE,
    SizeNS,
    SizeNWSE,
    SizeNESW,
    Sizing,
}

pub(crate) const LEFT: i32 = 1;
pub(crate) const RIGHT: i32 = 2;
pub(crate) const TOP: i32 = 4;
pub(crate) const BOTTOM: i32 = 8;
pub(crate) const INSIDE: i32 = 16;
pub(crate) const OUTSIDE: i32 = 32;

pub(crate) fn hit_corners(
    corners: [PointF; 2],
    pos: PointF,
    reach: f32,
    mut diffs: Option<&mut PointF>,
) -> i32 {
    let (mut on_x, mut on_y) = (0, 0);
    for (corner, side) in corners.iter().zip(1..) {
        if (pos.x - corner.x).abs() < reach {
            if let Some(diffs) = diffs.as_deref_mut() {
                diffs.x = corner.x - pos.x;
            }
            on_x |= side;
        }
        if (pos.y - corner.y).abs() < reach {
            if let Some(diffs) = diffs.as_deref_mut() {
                diffs.y = corner.y - pos.y;
            }
            on_y |= side * TOP;
        }
    }
    let [first, last] = corners;
    let (first_x, first_y) = (first.x as i32 as f32, first.y as i32 as f32);
    let in_x = on_x != 0
        || (first_x <= last.x && first_x <= pos.x && last.x >= pos.x)
        || (first_x >= last.x && first_x >= pos.x && last.x <= pos.x);
    // MUST KILL: the y test compares the corners' x values
    let in_y = on_y != 0
        || (first_x <= last.x && first_y <= pos.y && last.y >= pos.y)
        || (first_x >= last.x && first_y >= pos.y && last.y <= pos.y);
    if !in_x || !in_y {
        OUTSIDE
    } else if on_x | on_y != 0 {
        on_x | on_y
    } else {
        INSIDE
    }
}

pub(crate) fn sort_corners(corners: &mut [PointF]) {
    let [first, last] = corners else {
        return;
    };
    if last.y < first.y {
        std::mem::swap(&mut first.y, &mut last.y);
    }
    if last.x < first.x {
        std::mem::swap(&mut first.x, &mut last.x);
    }
}

pub fn edge_pointer_shape(hit: i32) -> PointerShape {
    if hit < 4 {
        PointerShape::SizeWE
    } else if hit % 4 == 0 {
        PointerShape::SizeNS
    } else if hit == TOP + LEFT || hit == BOTTOM + RIGHT {
        PointerShape::SizeNWSE
    } else {
        PointerShape::SizeNESW
    }
}

pub fn line_warning(family: Family, line: &Line, video_ms: i64) -> LineWarning {
    let start = line.start.value.microseconds() / 1000;
    let end = line.end.value.microseconds() / 1000;
    let visible = video_ms >= start && video_ms < end;
    let comment_blocks = line.comment && family != Family::Drawing && family != Family::VectorClip;
    if visible && !comment_blocks {
        return LineWarning::None;
    }
    if line.comment {
        LineWarning::Comment
    } else {
        LineWarning::NotVisible
    }
}

pub fn translation_mode(session: &DocumentSession) -> bool {
    shows_translations(session.document())
}

pub fn shows_translations(document: &SubtitleDocument) -> bool {
    document.script_info(b"TLMode") == Some(b"Yes")
}

/// Host contract provided by the video overlay layer or test harnesses.
pub trait VisualHost {
    fn view(&self) -> &VideoView;
    fn session(&self) -> Option<&DocumentSession>;
    fn active_line(&self) -> Option<LineId>;
    fn batch_targets(&self) -> Vec<LineId>;
    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal>;
    fn gesture(&self) -> Option<&Gesture>;
    fn gesture_mut(&mut self) -> Option<&mut Gesture>;
    fn commit_gesture(&mut self) -> Result<(), CommandRefusal>;
    fn cancel_gesture(&mut self);
    fn measure_label(&self, text: &str) -> (i32, i32);
    fn tool_changed(&mut self);

    fn message(&self, id: &'static str) -> String {
        id.to_owned()
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Arrow
    }
    fn set_pointer_shape(&mut self, _shape: PointerShape) {}
    fn has_arrow(&self) -> bool {
        self.pointer_shape() == PointerShape::Arrow
    }
    fn handle_colours(&self) -> HandleColours {
        HandleColours::default()
    }
    fn undo_step(&mut self, _revision: u64) -> bool {
        false
    }
    fn video_time_ms(&self) -> i64 {
        0
    }
    /// How far the picture shows `line` from its place on [`view`](Self::view), in script pixels.
    fn shown_beside(&self, _line: LineId) -> PointF {
        PointF::default()
    }
    fn timebase(&self) -> LegacyTimebase {
        LegacyTimebase::default()
    }
    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        None
    }
    /// `spec` as the file would keep it for that many Lines, or `None` when the file keeps no
    /// tool settings and gets the Lines themselves.
    fn settled_gradient(&self, _spec: &gradient::Spec, _lines: usize) -> Option<gradient::Spec> {
        None
    }
    /// The gradient the file keeps for each of `lines`.
    fn kept_gradients(&self, lines: &[LineId]) -> Vec<Option<KeptGradient>> {
        vec![None; lines.len()]
    }
    /// Makes the file keep `spec` for `lines`, as one undo step.
    fn keep_gradient(
        &mut self,
        _lines: &[LineId],
        _spec: &gradient::Spec,
    ) -> Result<(), GradientRefusal> {
        Err(GradientRefusal::NotEditable)
    }
    fn font_reloads(&self) -> u64 {
        0
    }
    fn font_leased(&self, _name: &str) -> bool {
        false
    }
    fn falls_back_to_leased(&self, _font: &str, _bold: bool, _italic: bool, _text: &str) -> bool {
        false
    }
    fn shape_clipper(&self) -> &dyn ShapeClipper {
        static DEFAULT: HikariShapeClipper = HikariShapeClipper;
        &DEFAULT
    }
    fn ignore_filtered(&self) -> bool {
        false
    }
    fn handle_scale(&self) -> f32 {
        1.0
    }
    fn log(&mut self, _notice: ToolNotice) {}
    fn notice(&mut self, _notice: ToolNotice) {}
    fn freehand_smoothing(&self, _family: Family) -> Option<i32> {
        None
    }
    fn set_freehand_smoothing(&mut self, _family: Family, _smoothing: i32) {}
    fn shape_presets(&self) -> Option<&[ShapePreset]> {
        None
    }
    fn editor_selection(&self) -> (usize, usize) {
        (0, 0)
    }
    fn set_editor_selection(&mut self, _from: usize, _to: usize) {}
    fn shown_lines(&self) -> Option<Box<dyn Fn(LineId) -> bool + '_>> {
        None
    }
    fn all_tags_settings(&self) -> Option<&[AllTagsSetting]> {
        None
    }
    fn editor_hotkey(&self, id: i32) -> &str {
        match id {
            3015 => "Ctrl-,",
            3016 => "Ctrl-.",
            _ => "",
        }
    }
    fn bell(&mut self) {}
}

pub fn unit_of(host: &dyn VisualHost) -> f32 {
    host.view().device_pixel_ratio() as f32 * host.handle_scale()
}

pub(crate) fn toggles_to_bits(toggles: &[bool]) -> i32 {
    toggles
        .iter()
        .enumerate()
        .fold(0, |bits, (i, &on)| bits | (i32::from(on) << i))
}

pub(crate) fn set_toggles_from_bits(toggles: &mut [bool], bits: i32) {
    for (i, slot) in toggles.iter_mut().enumerate() {
        *slot = (bits & (1 << i)) != 0;
    }
}

/// Pure-logic visual tool state machine driven by pointer/key events and emitting [`Overlay`]s.
pub trait VisualTool {
    fn family(&self) -> Family;
    fn reset(&mut self, host: &mut dyn VisualHost);
    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost);
    fn overlay(&self, host: &dyn VisualHost) -> Overlay;

    fn takes_key(&self, _event: &Key) -> bool {
        false
    }
    fn key(&mut self, _event: &Key, _host: &mut dyn VisualHost) -> bool {
        false
    }
    fn takes_wheel(&self, _shift: bool, _control: bool) -> bool {
        false
    }
    fn keeps_state_after_commit(&self) -> bool {
        false
    }
    fn takes_middle_button(&self) -> bool {
        false
    }
    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        Vec::new()
    }
    fn set_value(
        &mut self,
        _name: &str,
        _text: &str,
        _host: &mut dyn VisualHost,
        _edit: ValueEdit,
    ) -> bool {
        false
    }
    fn warns_outside_line(&self) -> bool {
        self.family() != Family::Crosshair
    }
    fn warning(&self, _host: &dyn VisualHost) -> Option<LineWarning> {
        None
    }
    fn blocked(&mut self, _host: &mut dyn VisualHost) {}
    fn selected(&mut self, _host: &mut dyn VisualHost) {}
    fn preview_option(&mut self, _name: &str, _index: i32, _host: &mut dyn VisualHost) {}
    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        Vec::new()
    }
    fn set_option(&mut self, _name: &str, _value: i32, _host: &mut dyn VisualHost) -> bool {
        false
    }
    fn mark_value(&mut self, _name: &str, _host: &mut dyn VisualHost) -> bool {
        false
    }
    fn targets_changed(&mut self, _host: &mut dyn VisualHost) {}
    /// The host's shape presets changed. `selection` is the row to keep; `shown` is false for a
    /// tool that is not the active one.
    fn presets_changed(&mut self, _selection: i32, _host: &mut dyn VisualHost, _shown: bool) {}
    /// The host's tag definitions changed. `old_names` are the names before, with renames applied.
    fn definitions_changed(
        &mut self,
        _old_names: &[String],
        _host: &mut dyn VisualHost,
        _shown: bool,
    ) {
    }
    /// The visible tag whose stored placing the `variant` option sets.
    fn placing_tag(&self) -> Option<usize> {
        None
    }
    fn last_change(&self, _host: &dyn VisualHost) -> Option<LastChange> {
        None
    }
    fn edit_last_change(&mut self, _name: &str, _text: &str, _host: &mut dyn VisualHost) -> bool {
        false
    }
    fn dismiss_last_change(&mut self) {}
    fn segment_at(&self, _pos: PointF, _host: &dyn VisualHost) -> Option<Segment> {
        None
    }
    fn edit_segment(
        &mut self,
        _segment: Segment,
        _edit: SegmentEdit,
        _pos: PointF,
        _host: &mut dyn VisualHost,
    ) -> bool {
        false
    }
    fn cancel_pending(&mut self, _host: &mut dyn VisualHost) -> bool {
        false
    }
    fn has_pending(&self) -> bool {
        false
    }
    fn preview_lines(&self, _host: &dyn VisualHost) -> Vec<Line> {
        Vec::new()
    }
    fn hidden_lines(&self, _host: &dyn VisualHost) -> Vec<LineId> {
        Vec::new()
    }
}

fn distance_to_segment(p: PointF, a: PointF, b: PointF) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length2 = dx * dx + dy * dy;
    let t = if length2 > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - (a.x + t * dx)).exact_hypot(p.y - (a.y + t * dy))
}

fn inside_polygon(polygon: &[PointF], p: PointF) -> bool {
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let a = polygon[i];
        let b = polygon[j];
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn distance_to_handle(handle: &NamedHandle, p: PointF) -> f32 {
    let path = &handle.path;
    if path.len() == 1 {
        return (p.x - path[0].x).exact_hypot(p.y - path[0].y);
    }
    if handle.filled && path.len() > 2 && inside_polygon(path, p) {
        return 0.0;
    }
    let mut best = f32::INFINITY;
    for i in 1..path.len() {
        best = best.min(distance_to_segment(p, path[i - 1], path[i]));
    }
    if (handle.closed || handle.filled) && path.len() > 2 {
        best = best.min(distance_to_segment(p, path[path.len() - 1], path[0]));
    }
    best
}

pub fn named_handle_at(overlay: &Overlay, pos: PointF) -> Option<i32> {
    let mut found = None;
    let mut found_dot = false;
    let mut nearest = f32::INFINITY;
    for handle in &overlay.named {
        if handle.path.is_empty() {
            continue;
        }
        let dot = handle.path.len() == 1;
        let distance = distance_to_handle(handle, pos);
        if distance > handle.reach
            || (found_dot && !dot)
            || (dot == found_dot && distance > nearest)
        {
            continue;
        }
        nearest = distance;
        found_dot = dot;
        found = Some(handle.name);
    }
    found
}
