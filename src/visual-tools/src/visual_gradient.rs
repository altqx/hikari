use hikari_cmath_sys::ExactMaths;
use std::f64::consts::PI;

use hikari_seams::TextMeasurePort;
use hikari_subtitle::{Line, LineId};

use crate::gradient::{
    self, LineIn, MaskShape, Mode, Problem, Spec, Strip, TagStops, by_char_text, by_line_text,
    mask_text, start_value, strip_shapes, strips, strips_from_stops, vector_clip,
};
use crate::gradient_geometry::{MaskFrame, Point, Rect, linear_frame};
use crate::script::start_ms;
use crate::tag_lerp::{self as lerp, Blend, Kind, Value};
use crate::tools::{
    Family, Key, NamedHandle, Overlay, OverlayLine, OverlayPolygon, OverlayText, Pointer,
    PointerButton, PointerKind, PointerShape, ToolNotice, ToolOption, ToolOptionKind, ToolValue,
    VALUE_LIMIT, ValueEdit, VisualHost, VisualTool, family_info, keys, parse_value, unit_of,
};
use crate::transform::{self, Context};
use crate::view::{IntRect, PointF, VideoView};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GradientTag {
    pub key: &'static str,
    pub name: &'static str,
    pub section: i32,
}

const STRIP_OUTLINE: u32 = 0x90FF_FFFF;
const GUIDE: u32 = 0xFFBB_0000;
const PROBLEM_TEXT: u32 = 0xFFFF_D54F;
const MODE_COUNT: usize = 7;

struct ModeInfo {
    icon: &'static str,
    name: &'static str,
}

const MODES: [ModeInfo; MODE_COUNT] = [
    ModeInfo {
        icon: "gradient-rect",
        name: "Rectangle strips",
    },
    ModeInfo {
        icon: "gradient-rotated",
        name: "Rotated strips",
    },
    ModeInfo {
        icon: "gradient-skew",
        name: "Skewed strips",
    },
    ModeInfo {
        icon: "gradient-clip-edge",
        name: "Strips along the clip",
    },
    ModeInfo {
        icon: "gradient-vector",
        name: "Wedge strips",
    },
    ModeInfo {
        icon: "gradient-by-char",
        name: "By character",
    },
    ModeInfo {
        icon: "gradient-by-line",
        name: "By line",
    },
];

static GRADIENT_TAGS: [GradientTag; 26] = [
    GradientTag {
        key: "1c",
        name: "Primary colour",
        section: 0,
    },
    GradientTag {
        key: "2c",
        name: "Secondary colour",
        section: 0,
    },
    GradientTag {
        key: "3c",
        name: "Outline colour",
        section: 0,
    },
    GradientTag {
        key: "4c",
        name: "Shadow colour",
        section: 0,
    },
    GradientTag {
        key: "alpha",
        name: "Alpha",
        section: 0,
    },
    GradientTag {
        key: "1a",
        name: "Primary alpha",
        section: 0,
    },
    GradientTag {
        key: "2a",
        name: "Secondary alpha",
        section: 0,
    },
    GradientTag {
        key: "3a",
        name: "Outline alpha",
        section: 0,
    },
    GradientTag {
        key: "4a",
        name: "Shadow alpha",
        section: 0,
    },
    GradientTag {
        key: "bord",
        name: "Border",
        section: 1,
    },
    GradientTag {
        key: "xbord",
        name: "Border X",
        section: 1,
    },
    GradientTag {
        key: "ybord",
        name: "Border Y",
        section: 1,
    },
    GradientTag {
        key: "shad",
        name: "Shadow",
        section: 1,
    },
    GradientTag {
        key: "xshad",
        name: "Shadow X",
        section: 1,
    },
    GradientTag {
        key: "yshad",
        name: "Shadow Y",
        section: 1,
    },
    GradientTag {
        key: "blur",
        name: "Blur",
        section: 1,
    },
    GradientTag {
        key: "be",
        name: "Blur edges",
        section: 1,
    },
    GradientTag {
        key: "fs",
        name: "Font size",
        section: 2,
    },
    GradientTag {
        key: "fsp",
        name: "Letter spacing",
        section: 2,
    },
    GradientTag {
        key: "fscx",
        name: "Scale X",
        section: 2,
    },
    GradientTag {
        key: "fscy",
        name: "Scale Y",
        section: 2,
    },
    GradientTag {
        key: "frz",
        name: "Rotation Z",
        section: 2,
    },
    GradientTag {
        key: "frx",
        name: "Rotation X",
        section: 2,
    },
    GradientTag {
        key: "fry",
        name: "Rotation Y",
        section: 2,
    },
    GradientTag {
        key: "fax",
        name: "Shear X",
        section: 2,
    },
    GradientTag {
        key: "fay",
        name: "Shear Y",
        section: 2,
    },
];

pub fn gradient_tags() -> &'static [GradientTag] {
    &GRADIENT_TAGS
}

/// The Fluent message id of the reason.
pub const fn gradient_problem_id(problem: Problem) -> &'static str {
    match problem {
        Problem::NoTags => "visual-tools-choose-a-tag-for-the",
        Problem::TooFewStops => "visual-tools-pick-two-or-more-lines",
        Problem::StopsDiffer => "visual-tools-the-picked-lines-must-have",
        Problem::NothingDiffers => "visual-tools-no-tag-differs-between-the",
        Problem::NoLength => "visual-tools-drag-from-where-the-gradient",
        Problem::NoArea => "visual-tools-the-line-has-no-text",
        Problem::NeedsClip => "visual-tools-strips-along-the-clip-need",
        Problem::InverseClip => "visual-tools-gradients-do-not-work-on",
        Problem::NoText => "visual-tools-no-characters-on-the-line",
    }
}

pub fn gradient_problem_text(problem: Problem) -> &'static str {
    match problem {
        Problem::NoTags => "Choose a tag for the gradient",
        Problem::TooFewStops => "Pick two or more lines as stops",
        Problem::StopsDiffer => "The picked lines must have the same text and tag blocks",
        Problem::NothingDiffers => "No tag differs between the picked lines",
        Problem::NoLength => "Drag from where the gradient starts to where it ends",
        Problem::NoArea => "The line has no text or clip to cover",
        Problem::NeedsClip => "Strips along the clip need a clip on the line",
        Problem::InverseClip => "Gradients do not work on an inverse clip",
        Problem::NoText => "No characters on the line",
    }
}

fn strip_mode(m: Mode) -> bool {
    matches!(m, Mode::Rect | Mode::Rotated | Mode::Skew | Mode::ClipEdge)
}

fn linear_mode(m: Mode) -> bool {
    matches!(m, Mode::Rect | Mode::Rotated | Mode::Skew)
}

fn to_script(v: &VideoView, x: f32, y: f32) -> Point {
    Point {
        x: (f64::from(x) / f64::from(v.zoom_scale().x) + f64::from(v.zoom_move().x))
            * f64::from(v.coeff_w()),
        y: (f64::from(y) / f64::from(v.zoom_scale().y) + f64::from(v.zoom_move().y))
            * f64::from(v.coeff_h()),
    }
}

fn to_view(v: &VideoView, p: Point) -> PointF {
    PointF::new(
        ((p.x / f64::from(v.coeff_w())) - f64::from(v.zoom_move().x)) as f32 * v.zoom_scale().x,
        ((p.y / f64::from(v.coeff_h())) - f64::from(v.zoom_move().y)) as f32 * v.zoom_scale().y,
    )
}

fn dot(a: Point, b: Point) -> f64 {
    a.x * b.x + a.y * b.y
}

fn format_number(value: f64, decimals: usize) -> String {
    let mut s = format!("{value:.decimals$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_owned() } else { s }
}

fn channel_count(kind: Kind) -> usize {
    match kind {
        Kind::Colour => 3,
        Kind::Point => 2,
        Kind::Rect => 4,
        Kind::Number | Kind::Alpha => 1,
    }
}

fn channel_slot(kind: Kind, channel: usize) -> usize {
    if kind == Kind::Colour {
        2 - channel
    } else {
        channel
    }
}

fn channel_label(kind: Kind, channel: usize) -> String {
    match kind {
        Kind::Colour => ["R", "G", "B"][channel].to_owned(),
        Kind::Point => ["X", "Y"][channel].to_owned(),
        _ => format_number((channel + 1) as f64, 2),
    }
}

fn channel_limit(kind: Kind) -> f64 {
    if matches!(kind, Kind::Colour | Kind::Alpha) {
        255.0
    } else {
        VALUE_LIMIT
    }
}

/// A Line as the gradient reads it.
#[derive(Clone, Debug)]
pub struct GradientSource {
    pub record: Line,
    pub input: LineIn,
}

impl GradientSource {
    pub fn read(ctx: &Context<'_>, record: Line) -> Self {
        let rect = transform::line_box(ctx, &record, &mut |_| {}).map(|(p1, p2)| Rect {
            x1: f64::from(p1.x),
            y1: f64::from(p1.y),
            x2: f64::from(p2.x),
            y2: f64::from(p2.y),
        });
        let input = LineIn {
            text: String::from_utf8_lossy(&record.text).into_owned(),
            style: transform::line_style(ctx, &record.style),
            rect,
        };
        Self { record, input }
    }
}

/// What a gradient makes of one of its Lines.
#[derive(Clone, Debug, PartialEq)]
pub enum GradientChange {
    /// The Lines in its place.
    Strips(Vec<Strip>),
    /// Its own new text.
    Text(String),
}

impl GradientChange {
    pub fn lines(&self, source: &Line) -> Vec<Line> {
        let with_text = |text: &String| Line {
            text: text.as_bytes().to_vec(),
            ..source.clone()
        };
        match self {
            Self::Strips(strips) => strips
                .iter()
                .map(|strip| Line {
                    comment: false,
                    ..with_text(&strip.text)
                })
                .collect(),
            Self::Text(text) => vec![with_text(text)],
        }
    }
}

/// Whether the gradient's values come from its Lines, so that they share one row of strips.
pub fn gradient_is_between_lines(spec: &Spec) -> bool {
    strip_mode(spec.mode) && spec.picked_lines
}

/// What the gradient makes of `source`, the `index`th of its `count` Lines, on its own.
pub fn gradient_change(
    spec: &Spec,
    source: &GradientSource,
    (index, count): (usize, usize),
    measure: Option<&dyn TextMeasurePort>,
) -> Result<GradientChange, Problem> {
    let input = &source.input;
    if strip_mode(spec.mode) {
        return strips(spec, input).map(GradientChange::Strips);
    }
    let text = match spec.mode {
        Mode::Wedge => mask_text(spec, input),
        Mode::ByLine => by_line_text(spec, input, index, count),
        _ => {
            let style = input.style.to_text_measure_style();
            let width = |text: &str| measure?.measure(&style, text).map(|size| size.width);
            by_char_text(spec, input, Some(&width))
        }
    };
    text.map(GradientChange::Text)
}

/// What the gradient makes of each of its Lines, in their order.
pub fn gradient_changes(
    spec: &Spec,
    sources: &[GradientSource],
    measure: Option<&dyn TextMeasurePort>,
) -> Result<Vec<GradientChange>, Problem> {
    if gradient_is_between_lines(spec) {
        let stops: Vec<LineIn> = sources.iter().map(|source| source.input.clone()).collect();
        let strips = strips_from_stops(spec, &stops)?;
        let mut changes = vec![GradientChange::Strips(Vec::new()); sources.len() - 1];
        changes.push(GradientChange::Strips(strips));
        return Ok(changes);
    }
    let count = sources.len();
    let each = sources.iter().enumerate();
    each.map(|(index, source)| gradient_change(spec, source, (index, count), measure))
        .collect()
}

/// A gradient the file keeps as its settings, instead of the Lines it makes.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptGradient {
    pub spec: Spec,
    pub lines: Vec<LineId>,
}

/// Why the file can't keep a gradient for these Lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientRefusal {
    /// Another tool already makes Lines from one of them.
    AnotherTool,
    /// One is a karaoke Line, or comes from an included file.
    NotOwnLine,
    /// The Document takes no edit now.
    NotEditable,
}

/// Whether the gradient's Lines need one block together.
pub fn gradient_shares_a_block(spec: &Spec) -> bool {
    gradient_is_between_lines(spec) || spec.mode == Mode::ByLine
}

#[derive(Default)]
pub struct GradientTool {
    spec: Spec,
    kept: Option<KeptGradient>,
    is_unchanged: bool,
    current: String,
    placed: bool,
    line_set: bool,
    mask_set: bool,
    fresh: bool,
    grabbed: i32,
    problem: Option<Problem>,
    preview: Vec<Line>,
    hidden: Vec<LineId>,
    replaced: Vec<(LineId, Vec<Vec<u8>>)>,
    changed: Vec<(LineId, Vec<u8>)>,
}

fn ids_of(sources: &[GradientSource]) -> Vec<LineId> {
    sources.iter().map(|source| source.record.id).collect()
}

/// Whether the file already keeps `spec` for exactly these Lines.
fn is_kept(host: &dyn VisualHost, spec: &Spec, lines: &[LineId]) -> bool {
    let kept = host.kept_gradients(lines);
    let has_own_block = !gradient_shares_a_block(spec);
    !lines.is_empty()
        && kept.len() == lines.len()
        && kept.iter().zip(lines).all(|(kept, line)| {
            kept.as_ref().is_some_and(|kept| {
                kept.spec == *spec
                    && (kept.lines == lines || has_own_block && kept.lines == [*line])
            })
        })
}

impl GradientTool {
    pub fn new() -> Self {
        Self {
            grabbed: -1,
            ..Self::default()
        }
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    pub fn current_tag(&self) -> &str {
        &self.current
    }

    pub fn problem(&self) -> Option<Problem> {
        self.problem
    }

    fn targets(&self, host: &dyn VisualHost) -> Vec<GradientSource> {
        let Some(session) = host.session() else {
            return Vec::new();
        };
        let mut ctx = Context::from_host(host, true);
        let is_kept_in_file = host.settled_gradient(&self.spec, 1).is_some();
        let draft = session.draft_record();
        let record = |id: LineId| match &draft {
            Some(draft) if draft.id == id => Some(draft.clone()),
            _ => session.document().line(id).map(|line| (**line).clone()),
        };
        let mut targets = host.batch_targets();
        if let Some(kept) = &self.kept
            && targets.iter().all(|id| kept.lines.contains(id))
        {
            targets.clone_from(&kept.lines);
        }
        let mut read = |line: Line| {
            if is_kept_in_file {
                ctx.time_ms = start_ms(&line);
            }
            GradientSource::read(&ctx, line)
        };
        targets
            .into_iter()
            .filter_map(record)
            .map(&mut read)
            .collect()
    }

    fn needs_drag(&self) -> bool {
        linear_mode(self.spec.mode) || self.spec.mode == Mode::Wedge
    }

    fn refresh(&mut self, host: &dyn VisualHost) {
        self.preview.clear();
        self.hidden.clear();
        self.replaced.clear();
        self.changed.clear();
        self.problem = None;
        self.is_unchanged = false;
        if !self.placed || host.session().is_none() {
            return;
        }
        let ts = self.targets(host);
        if ts.is_empty() {
            return;
        }
        if gradient_is_between_lines(&self.spec) && ts.len() < 2 {
            self.problem = Some(Problem::TooFewStops);
            return;
        }
        let settled = host.settled_gradient(&self.spec, ts.len());
        self.is_unchanged = settled
            .as_ref()
            .is_some_and(|spec| is_kept(host, spec, &ids_of(&ts)));
        let spec = settled.as_ref().unwrap_or(&self.spec);
        let changes = match gradient_changes(spec, &ts, host.text_measure()) {
            Ok(changes) => changes,
            Err(problem) => {
                self.problem = Some(problem);
                return;
            }
        };
        if self.is_unchanged {
            return;
        }
        for (source, change) in ts.iter().zip(changes) {
            let id = source.record.id;
            let lines = change.lines(&source.record);
            let mut texts = lines.iter().map(|line| line.text.clone());
            self.hidden.push(id);
            match change {
                GradientChange::Strips(_) => self.replaced.push((id, texts.collect())),
                GradientChange::Text(_) => self.changed.extend(texts.next().map(|text| (id, text))),
            }
            self.preview.extend(lines);
        }
    }

    /// Shows the gradient the file keeps for the active Line, unless it is the one already shown.
    fn open_kept(&mut self, host: &dyn VisualHost) {
        let kept = host
            .active_line()
            .and_then(|line| host.kept_gradients(&[line]).pop().flatten());
        if kept == self.kept {
            return;
        }
        self.grabbed = -1;
        self.placed = kept.is_some();
        self.line_set = self.placed;
        self.mask_set = self.placed;
        if let Some(kept) = &kept {
            self.show(kept.spec.clone());
        }
        self.kept = kept;
    }

    fn show(&mut self, spec: Spec) {
        self.current = spec
            .tags
            .last()
            .map_or_else(String::new, |tag| tag.key.clone());
        self.spec = spec;
    }

    /// Gives the file the gradient to keep. It stays open in the tool.
    fn keep(&mut self, spec: &Spec, host: &mut dyn VisualHost) -> bool {
        if self.is_unchanged {
            return false;
        }
        let lines = ids_of(&self.targets(host));
        if let Err(refusal) = host.keep_gradient(&lines, spec) {
            host.bell();
            host.notice(ToolNotice::GradientRefused(refusal));
            return false;
        }
        self.kept = host
            .active_line()
            .and_then(|line| host.kept_gradients(&[line]).pop().flatten());
        self.refresh(host);
        host.tool_changed();
        true
    }

    fn stops_of_mut(&mut self, key: &str) -> Option<&mut TagStops> {
        self.spec.tags.iter_mut().find(|t| t.key == key)
    }

    fn add_tag(&mut self, key: &str, host: &dyn VisualHost) {
        self.current = key.to_owned();
        if self.spec.tags.iter().any(|t| t.key == self.current) {
            return;
        }
        let Some(spec) = lerp::tag_spec(key) else {
            return;
        };
        let mut from = Value::default();
        let ts = self.targets(host);
        if let Some(first) = ts.first()
            && let Some(start) = start_value(&first.input.text, key, &first.input.style)
        {
            from = start;
        }
        let mut to = from;
        if spec.kind == Kind::Colour {
            for i in 0..3 {
                to.v[i] = 255.0 - from.v[i];
            }
        } else if spec.kind == Kind::Alpha {
            to.v[0] = 255.0 - from.v[0];
        }
        self.spec.tags.push(TagStops {
            key: self.current.clone(),
            from,
            to,
        });
    }

    fn seed(&mut self, host: &dyn VisualHost) {
        let ts = self.targets(host);
        let Some(first) = ts.first() else {
            return;
        };
        let Some(clip) = vector_clip(&first.input.text) else {
            return;
        };
        if clip.len() != 1 {
            return;
        }
        let c = &clip[0];
        if self.spec.mode == Mode::Wedge && c.len() == 3 {
            self.spec.mask = MaskFrame {
                p1: c[0],
                p2: c[1],
                p3: c[2],
            };
            self.mask_set = true;
        } else if self.spec.mode == Mode::Skew && c.len() == 4 {
            let Some(frame) = linear_frame(c[0], c[1], 0.0) else {
                return;
            };
            let mut edge = Point {
                x: c[3].x - c[0].x,
                y: c[3].y - c[0].y,
            };
            if dot(edge, frame.edge) < 0.0 {
                edge = Point {
                    x: -edge.x,
                    y: -edge.y,
                };
            }
            let skew = dot(edge, frame.dir).exact_atan2(dot(edge, frame.edge)) * 180.0 / PI;
            if skew.abs() >= 90.0 {
                return;
            }
            self.spec.start = c[0];
            self.spec.end = c[1];
            self.spec.skew = skew;
            self.line_set = true;
        }
    }

    fn place(&mut self, host: &dyn VisualHost) {
        if !self.mask_set && !self.line_set {
            self.seed(host);
        }
        self.placed = !self.needs_drag()
            || if self.spec.mode == Mode::Wedge {
                self.mask_set
            } else {
                self.line_set
            };
    }

    fn handle(&self, index: i32) -> Option<Point> {
        if self.spec.mode == Mode::Wedge {
            let three_points = matches!(self.spec.shape, MaskShape::Wedge | MaskShape::Box);
            return match index {
                0 => Some(self.spec.mask.p1),
                1 => Some(self.spec.mask.p2),
                2 if three_points => Some(self.spec.mask.p3),
                _ => None,
            };
        }
        if !linear_mode(self.spec.mode) {
            return None;
        }
        match index {
            0 => Some(self.spec.start),
            1 => Some(self.spec.end),
            2 if self.spec.mode == Mode::Skew => {
                let frame = linear_frame(self.spec.start, self.spec.end, self.spec.skew)?;
                let mid = Point {
                    x: (self.spec.start.x + self.spec.end.x) / 2.0,
                    y: (self.spec.start.y + self.spec.end.y) / 2.0,
                };
                let reach = frame.length / 3.0;
                Some(Point {
                    x: mid.x + frame.edge.x * reach,
                    y: mid.y + frame.edge.y * reach,
                })
            }
            _ => None,
        }
    }

    fn move_handle(&mut self, index: i32, to: Point) {
        if self.spec.mode == Mode::Wedge {
            match index {
                0 => self.spec.mask.p1 = to,
                1 => self.spec.mask.p2 = to,
                _ => self.spec.mask.p3 = to,
            }
            return;
        }
        match index {
            0 => self.spec.start = to,
            1 => self.spec.end = to,
            _ => {
                if let Some(square) = linear_frame(self.spec.start, self.spec.end, 0.0) {
                    let mid = Point {
                        x: (self.spec.start.x + self.spec.end.x) / 2.0,
                        y: (self.spec.start.y + self.spec.end.y) / 2.0,
                    };
                    let mut arm = Point {
                        x: to.x - mid.x,
                        y: to.y - mid.y,
                    };
                    if dot(arm, square.edge) < 0.0 {
                        arm = Point {
                            x: -arm.x,
                            y: -arm.y,
                        };
                    }
                    let skew = dot(arm, square.dir).exact_atan2(dot(arm, square.edge)) * 180.0 / PI;
                    self.spec.skew = ((skew * 10.0).round() / 10.0).clamp(-85.0, 85.0);
                }
            }
        }
    }

    fn handle_at(&self, at: PointF, host: &dyn VisualHost) -> i32 {
        let reach = 7.0 * unit_of(host);
        for i in (0..=2).rev() {
            if let Some(p) = self.handle(i) {
                let v = to_view(host.view(), p);
                if (v.x - at.x).abs() <= reach && (v.y - at.y).abs() <= reach {
                    return i;
                }
            }
        }
        -1
    }

    pub fn apply(&mut self, host: &mut dyn VisualHost) -> bool {
        self.refresh(host);
        if !self.placed || host.gesture().is_some() {
            return false;
        }
        if let Some(problem) = self.problem {
            host.bell();
            host.notice(ToolNotice::GradientProblem(problem));
            return false;
        }
        let count = self.targets(host).len();
        if let Some(spec) = host.settled_gradient(&self.spec, count) {
            return self.keep(&spec, host);
        }
        let mut ids: Vec<LineId> = Vec::with_capacity(self.replaced.len() + self.changed.len());
        for (id, _) in &self.replaced {
            ids.push(*id);
        }
        for (id, _) in &self.changed {
            ids.push(*id);
        }
        if ids.is_empty() {
            return false;
        }
        if host
            .begin_gesture(ids, family_info(Family::Gradient).history.to_owned())
            .is_err()
        {
            return false;
        }
        if let Some(gesture) = host.gesture_mut() {
            for (id, texts) in &self.replaced {
                gesture.stage_replacement_texts(*id, texts.clone());
            }
            for (id, text) in &self.changed {
                gesture.stage(*id, text.clone(), false);
            }
        }
        let done = host.commit_gesture().is_ok();
        if done {
            self.placed = false;
            self.line_set = false;
            self.mask_set = false;
        }
        self.refresh(host);
        host.tool_changed();
        done
    }
}

impl VisualTool for GradientTool {
    fn family(&self) -> Family {
        Family::Gradient
    }

    fn selected(&mut self, host: &mut dyn VisualHost) {
        self.grabbed = -1;
        self.line_set = false;
        self.mask_set = false;
        self.kept = None;
        self.open_kept(host);
        if self.kept.is_none() {
            if self.spec.tags.is_empty() {
                self.add_tag("1c", host);
            }
            self.place(host);
        }
        self.refresh(host);
        host.tool_changed();
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.grabbed = -1;
        self.open_kept(host);
        if self.spec.tags.is_empty() && self.kept.is_none() {
            self.add_tag("1c", host);
        }
        self.refresh(host);
        host.tool_changed();
    }

    fn targets_changed(&mut self, host: &mut dyn VisualHost) {
        self.open_kept(host);
        self.refresh(host);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        let at = PointF::new(event.x as f32, event.y as f32);
        let script = to_script(host.view(), at.x, at.y);
        if event.kind == PointerKind::Press && event.button == PointerButton::Left {
            self.fresh = false;
            self.grabbed = if self.placed {
                self.handle_at(at, host)
            } else {
                -1
            };
            if self.grabbed < 0 && self.needs_drag() {
                self.fresh = true;
                self.grabbed = 1;
                if self.spec.mode == Mode::Wedge {
                    self.spec.mask = MaskFrame {
                        p1: script,
                        p2: script,
                        p3: script,
                    };
                    self.mask_set = true;
                } else {
                    self.spec.start = script;
                    self.spec.end = script;
                    self.line_set = true;
                }
            }
            self.placed = true;
        } else if event.kind == PointerKind::Move && event.left_down && self.grabbed >= 0 {
            self.move_handle(self.grabbed, script);
            if self.fresh && self.spec.mode == Mode::Wedge {
                let base = Point {
                    x: self.spec.mask.p2.x - self.spec.mask.p1.x,
                    y: self.spec.mask.p2.y - self.spec.mask.p1.y,
                };
                self.spec.mask.p3 = Point {
                    x: self.spec.mask.p2.x - base.y / 2.0,
                    y: self.spec.mask.p2.y + base.x / 2.0,
                };
            }
        } else if event.kind == PointerKind::Release && event.button == PointerButton::Left {
            self.grabbed = -1;
            self.fresh = false;
        } else if event.kind == PointerKind::Move && !event.left_down {
            let shape = if self.placed && self.handle_at(at, host) >= 0 {
                PointerShape::Sizing
            } else {
                PointerShape::Arrow
            };
            if host.pointer_shape() != shape {
                host.set_pointer_shape(shape);
                host.tool_changed();
            }
            return;
        } else {
            return;
        }
        self.refresh(host);
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        self.placed
            && !event.control
            && !event.alt
            && matches!(event.key, keys::RETURN | keys::ENTER)
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        if !self.takes_key(event) {
            return false;
        }
        if !event.release {
            let _ = self.apply(host);
        }
        true
    }

    fn has_pending(&self) -> bool {
        self.placed && !self.is_unchanged
    }

    fn cancel_pending(&mut self, host: &mut dyn VisualHost) -> bool {
        if !self.has_pending() {
            return false;
        }
        match self.kept.clone() {
            Some(kept) => self.show(kept.spec),
            None => self.placed = false,
        }
        self.grabbed = -1;
        self.refresh(host);
        host.tool_changed();
        true
    }

    fn preview_lines(&self, _host: &dyn VisualHost) -> Vec<Line> {
        self.preview.clone()
    }

    fn hidden_lines(&self, _host: &dyn VisualHost) -> Vec<LineId> {
        self.hidden.clone()
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        if !self.placed {
            return out;
        }
        let v = host.view();
        if strip_mode(self.spec.mode) && (self.is_unchanged || !self.hidden.is_empty()) {
            let ts = self.targets(host);
            if let Some(first) = ts.first()
                && let Ok(shapes) = strip_shapes(&self.spec, &first.input)
            {
                for shape in shapes {
                    let mut outline = OverlayPolygon {
                        points: Vec::new(),
                        fill: 0,
                        border: STRIP_OUTLINE,
                        more: Vec::new(),
                        above: false,
                    };
                    for contour in shape {
                        let points: Vec<PointF> =
                            contour.into_iter().map(|p| to_view(v, p)).collect();
                        if outline.points.is_empty() {
                            outline.points = points;
                        } else {
                            outline.more.push(points);
                        }
                    }
                    if !outline.points.is_empty() {
                        out.polygons.push(outline);
                    }
                }
            }
        }
        if linear_mode(self.spec.mode) {
            out.lines.push(OverlayLine {
                from: to_view(v, self.spec.start),
                to: to_view(v, self.spec.end),
                width: 2.0,
                argb: GUIDE,
            });
            if let Some(skew) = self.handle(2) {
                let mid = Point {
                    x: (self.spec.start.x + self.spec.end.x) / 2.0,
                    y: (self.spec.start.y + self.spec.end.y) / 2.0,
                };
                out.lines.push(OverlayLine {
                    from: to_view(v, mid),
                    to: to_view(v, skew),
                    width: 1.0,
                    argb: GUIDE,
                });
            }
        } else if self.spec.mode == Mode::Wedge {
            out.lines.push(OverlayLine {
                from: to_view(v, self.spec.mask.p1),
                to: to_view(v, self.spec.mask.p2),
                width: 2.0,
                argb: GUIDE,
            });
            if self.handle(2).is_some() {
                out.lines.push(OverlayLine {
                    from: to_view(v, self.spec.mask.p2),
                    to: to_view(v, self.spec.mask.p3),
                    width: 1.0,
                    argb: GUIDE,
                });
            }
        }
        for i in 0..3 {
            let Some(p) = self.handle(i) else {
                continue;
            };
            let at = to_view(v, p);
            transform::draw_rect(&mut out, at, self.grabbed == i, 5.0);
            out.named.push(NamedHandle {
                path: vec![at],
                reach: 7.0 * out.unit,
                name: if self.spec.mode == Mode::Wedge {
                    2
                } else if i == 2 {
                    1
                } else {
                    0
                },
                closed: false,
                filled: false,
            });
            if self.spec.mode != Mode::Wedge {
                continue;
            }
            let label = format!("P{}", format_number((i + 1) as f64, 2));
            let (w, h) = host.measure_label(&label);
            let x = (at.x + 8.0 * out.unit).round() as i32;
            let y = (at.y - h as f32 - 4.0 * out.unit).round() as i32;
            out.texts.push(OverlayText {
                rect: IntRect::new(x, y, x + w, y + h),
                text: label,
                argb: 0xFFFF_FFFF,
                outline: true,
                pixel_size: 0,
            });
        }
        if let Some(problem) = self.problem {
            let text = gradient_problem_text(problem).to_owned();
            let (w, h) = host.measure_label(&text);
            let x = v.video_rect().left + (8.0 * out.unit) as i32;
            let y = v.video_rect().top + (8.0 * out.unit) as i32;
            out.texts.push(OverlayText {
                rect: IntRect::new(x, y, x + w, y + h),
                text,
                argb: PROBLEM_TEXT,
                outline: true,
                pixel_size: 0,
            });
        }
        out
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        let mut out = Vec::new();
        let add = |out: &mut Vec<ToolValue>,
                   name: String,
                   label: String,
                   value: f64,
                   step: f64,
                   unit: &str,
                   group: &str|
         -> usize {
            out.push(ToolValue {
                name,
                label,
                text: format_number(value, 2),
                editable: true,
                step,
                unit: unit.to_owned(),
                group: group.to_owned(),
                ..ToolValue::default()
            });
            out.len() - 1
        };
        let value_stops = self.spec.mode != Mode::Wedge
            && !(strip_mode(self.spec.mode) && self.spec.picked_lines);
        let spec = if self.current.is_empty() {
            None
        } else {
            lerp::tag_spec(&self.current)
        };
        let stops = self.spec.tags.iter().find(|t| t.key == self.current);
        if value_stops && let (Some(spec), Some(stops)) = (spec, stops) {
            let n = channel_count(spec.kind);
            for (role, role_name, value) in [("from", "From", stops.from), ("to", "To", stops.to)] {
                for c in 0..n {
                    let label = if n == 1 {
                        role_name.to_owned()
                    } else {
                        channel_label(spec.kind, c)
                    };
                    let group = if n == 1 { "" } else { role_name };
                    let idx = add(
                        &mut out,
                        format!("{role}{c}"),
                        label,
                        value.v[channel_slot(spec.kind, c)],
                        1.0,
                        "",
                        group,
                    );
                    if spec.kind == Kind::Colour && c == 0 {
                        let byte = |i: usize| (value.v[i].round() as i64).clamp(0, 255) as u32;
                        out[idx].swatch = 0xFF00_0000 | (byte(2) << 16) | (byte(1) << 8) | byte(0);
                    }
                }
            }
        }
        match self.spec.mode {
            Mode::Wedge => match self.spec.shape {
                MaskShape::Wedge => {
                    add(
                        &mut out,
                        "spacing".to_owned(),
                        "Spacing".to_owned(),
                        self.spec.spacing,
                        1.0,
                        "px",
                        "",
                    );
                    add(
                        &mut out,
                        "thickness".to_owned(),
                        "Thickness".to_owned(),
                        self.spec.thickness,
                        0.01,
                        "",
                        "",
                    );
                }
                MaskShape::Box | MaskShape::Ring => {
                    add(
                        &mut out,
                        "spacing".to_owned(),
                        "Spacing".to_owned(),
                        self.spec.spacing,
                        1.0,
                        "px",
                        "",
                    );
                }
                MaskShape::Star => {
                    add(
                        &mut out,
                        "spikes".to_owned(),
                        "Spikes".to_owned(),
                        f64::from(self.spec.spikes),
                        1.0,
                        "",
                        "",
                    );
                    add(
                        &mut out,
                        "centre".to_owned(),
                        "Centre".to_owned(),
                        self.spec.centre,
                        0.01,
                        "",
                        "",
                    );
                }
                MaskShape::Vignette => {
                    add(
                        &mut out,
                        "spacing".to_owned(),
                        "Spacing".to_owned(),
                        self.spec.spacing,
                        1.0,
                        "px",
                        "",
                    );
                    add(
                        &mut out,
                        "hole".to_owned(),
                        "Hole".to_owned(),
                        self.spec.hole,
                        0.01,
                        "",
                        "",
                    );
                }
            },
            Mode::ByChar | Mode::ByLine => {
                add(
                    &mut out,
                    "accel".to_owned(),
                    "Accel".to_owned(),
                    self.spec.accel,
                    0.05,
                    "",
                    "",
                );
            }
            _ => {
                add(
                    &mut out,
                    "strip".to_owned(),
                    "Strip".to_owned(),
                    self.spec.strip,
                    0.5,
                    "px",
                    "",
                );
                if linear_mode(self.spec.mode) {
                    add(
                        &mut out,
                        "overlap".to_owned(),
                        "Overlap".to_owned(),
                        self.spec.overlap,
                        0.5,
                        "px",
                        "",
                    );
                }
                add(
                    &mut out,
                    "accel".to_owned(),
                    "Accel".to_owned(),
                    self.spec.accel,
                    0.05,
                    "",
                    "",
                );
                if self.spec.mode == Mode::Skew {
                    add(
                        &mut out,
                        "skew".to_owned(),
                        "Skew".to_owned(),
                        self.spec.skew,
                        1.0,
                        "°",
                        "",
                    );
                }
            }
        }
        out
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        _edit: ValueEdit,
    ) -> bool {
        let Some(value) = parse_value(text) else {
            return false;
        };
        let role = if name.starts_with("from") {
            "from"
        } else if name.starts_with("to") {
            "to"
        } else {
            ""
        };
        if !role.is_empty() {
            let current = self.current.clone();
            let Some(spec) = lerp::tag_spec(&current) else {
                return false;
            };
            let Some(stops) = self.stops_of_mut(&current) else {
                return false;
            };
            let Ok(channel) = name[role.len()..].parse::<usize>() else {
                return false;
            };
            if channel >= channel_count(spec.kind) {
                return false;
            }
            let limit = channel_limit(spec.kind);
            let lower = if limit == 255.0 { 0.0 } else { -limit };
            let target = if role == "from" {
                &mut stops.from
            } else {
                &mut stops.to
            };
            target.v[channel_slot(spec.kind, channel)] = value.clamp(lower, limit);
        } else {
            match name {
                "strip" => self.spec.strip = value.clamp(0.5, 4096.0),
                "overlap" => self.spec.overlap = value.clamp(0.0, 4096.0),
                "accel" => self.spec.accel = value.clamp(0.01, 100.0),
                "skew" => self.spec.skew = value.clamp(-85.0, 85.0),
                "spacing" => self.spec.spacing = value.clamp(1.0, 4096.0),
                "thickness" => self.spec.thickness = value.clamp(0.0, 1.0),
                "spikes" => self.spec.spikes = value.round().clamp(3.0, 360.0) as i32,
                "centre" => self.spec.centre = value.clamp(0.0, 1.0),
                "hole" => self.spec.hole = value.clamp(0.0, 1.0),
                _ => return false,
            }
        }
        self.refresh(host);
        host.tool_changed();
        true
    }

    fn options(&self, host: &dyn VisualHost) -> Vec<ToolOption> {
        let mut out = Vec::new();
        for (i, info) in MODES.iter().enumerate() {
            out.push(ToolOption {
                name: format!("mode{i}"),
                kind: ToolOptionKind::Toggle,
                icon_role: info.icon.to_owned(),
                tooltip_key: info.name.to_owned(),
                checked: self.spec.mode as usize == i,
                ..ToolOption::default()
            });
        }
        if self.spec.mode == Mode::Wedge {
            out.push(ToolOption {
                name: "shape".to_owned(),
                kind: ToolOptionKind::Switch,
                tooltip_key: "Mask shape".to_owned(),
                choices: ["Wedge", "Box", "Ring", "Star", "Vignette"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                index: self.spec.shape as i32,
                group: "Shape".to_owned(),
                ..ToolOption::default()
            });
        } else {
            if strip_mode(self.spec.mode) {
                out.push(ToolOption {
                    name: "stops".to_owned(),
                    kind: ToolOptionKind::Switch,
                    tooltip_key: "Where the gradient takes its values from".to_owned(),
                    choices: vec!["Values".to_owned(), "Picked lines".to_owned()],
                    index: i32::from(self.spec.picked_lines),
                    group: "Stops".to_owned(),
                    ..ToolOption::default()
                });
            }
            if !(strip_mode(self.spec.mode) && self.spec.picked_lines) {
                let mut tag = ToolOption {
                    name: "tag".to_owned(),
                    kind: ToolOptionKind::Choice,
                    icon_role: "tag-list".to_owned(),
                    tooltip_key: "Tags the gradient changes".to_owned(),
                    searchable: true,
                    group: "Tag".to_owned(),
                    section_names: [
                        "In the gradient",
                        "Colour and alpha",
                        "Border, shadow and blur",
                        "Text",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    index: -1,
                    ..ToolOption::default()
                };
                for (i, info) in gradient_tags().iter().enumerate() {
                    let is_in = self.spec.tags.iter().any(|t| t.key == info.key);
                    tag.choices.push(info.name.to_owned());
                    tag.notes.push(format!("\\{}", info.key));
                    tag.sections.push(if is_in { 0 } else { info.section + 1 });
                    if info.key == self.current {
                        tag.index = i as i32;
                    }
                }
                out.push(tag);
                out.push(ToolOption {
                    name: "removeTag".to_owned(),
                    kind: ToolOptionKind::Action,
                    icon_role: "remove".to_owned(),
                    tooltip_key: "Remove the tag from the gradient".to_owned(),
                    enabled: !self.current.is_empty(),
                    group: "Tag".to_owned(),
                    ..ToolOption::default()
                });
            }
        }
        if self.spec.mode != Mode::Wedge {
            out.push(ToolOption {
                name: "blend".to_owned(),
                kind: ToolOptionKind::Switch,
                tooltip_key: "How colours mix".to_owned(),
                choices: vec!["RGB".to_owned(), "HSL".to_owned()],
                index: i32::from(self.spec.blend == Blend::Hsl),
                group: "Blend".to_owned(),
                after_values: true,
                ..ToolOption::default()
            });
        }
        if self.spec.mode == Mode::ByChar {
            out.push(ToolOption {
                name: "steps".to_owned(),
                kind: ToolOptionKind::Switch,
                tooltip_key: "How far along the text each character is".to_owned(),
                choices: vec!["By width".to_owned(), "By count".to_owned()],
                index: i32::from(!self.spec.measured),
                group: "Steps".to_owned(),
                after_values: true,
                ..ToolOption::default()
            });
        }
        if strip_mode(self.spec.mode) {
            out.push(ToolOption {
                name: "merge".to_owned(),
                kind: ToolOptionKind::Toggle,
                icon_role: "gradient-merge".to_owned(),
                tooltip_key: "Merge equal strips".to_owned(),
                checked: self.spec.merge,
                after_values: true,
                ..ToolOption::default()
            });
        }
        out.push(ToolOption {
            name: "apply".to_owned(),
            kind: ToolOptionKind::Action,
            icon_role: "commit".to_owned(),
            tooltip_key: "Apply gradient (Enter)".to_owned(),
            enabled: self.placed
                && self.problem.is_none()
                && !self.hidden.is_empty()
                && host.session().is_some(),
            after_values: true,
            ..ToolOption::default()
        });
        out
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if let Some(digit) = name.strip_prefix("mode")
            && digit.len() == 1
        {
            let mode = match digit.as_bytes()[0] {
                b'0' => Mode::Rect,
                b'1' => Mode::Rotated,
                b'2' => Mode::Skew,
                b'3' => Mode::ClipEdge,
                b'4' => Mode::Wedge,
                b'5' => Mode::ByChar,
                b'6' => Mode::ByLine,
                _ => return false,
            };
            self.spec.mode = mode;
            self.grabbed = -1;
            self.place(host);
        } else {
            match name {
                "shape" => {
                    self.spec.shape = match value {
                        0 => MaskShape::Wedge,
                        1 => MaskShape::Box,
                        2 => MaskShape::Ring,
                        3 => MaskShape::Star,
                        4 => MaskShape::Vignette,
                        _ => return false,
                    };
                }
                "stops" => self.spec.picked_lines = value == 1,
                "tag" => {
                    let tags = gradient_tags();
                    if value < 0 || value as usize >= tags.len() {
                        return false;
                    }
                    self.add_tag(tags[value as usize].key, host);
                }
                "removeTag" => {
                    self.spec.tags.retain(|t| t.key != self.current);
                    self.current = self
                        .spec
                        .tags
                        .last()
                        .map_or_else(String::new, |t| t.key.clone());
                }
                "blend" => {
                    self.spec.blend = if value == 1 { Blend::Hsl } else { Blend::Rgb };
                }
                "steps" => self.spec.measured = value == 0,
                "merge" => self.spec.merge = value != 0,
                "apply" => return self.apply(host),
                _ => return false,
            }
        }
        self.refresh(host);
        host.tool_changed();
        true
    }
}

pub use gradient::{
    LineIn as GradientLineIn, MaskShape as GradientMaskShape, Mode as GradientMode,
    Problem as GradientProblem, Spec as GradientSpec, TagStops as GradientTagStops,
};
