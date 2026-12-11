use hikari_seams::{TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{DocumentTime, Line, LineId};

use crate::clip::read_vector;
use crate::format::parse_c_double;
use crate::style::StyleValues;
use crate::text_on_path::{
    self, Align, Layout, Options, Path, Point, Unit, glyph_text, place, slide_steps,
};
use crate::tools::{
    Family, Key, Overlay, OverlayText, Pointer, PointerKind, Replacement, ToolNotice, ToolOption,
    ToolOptionKind, ToolValue, ValueEdit, VisualHost, VisualTool, family_info, is_arrow_key, keys,
    nudge_direction, parse_value, unit_of,
};
use crate::transform::{self, Context};
use crate::vector::{VectorCallbacks, VectorEditor, VectorFrame, VectorPoint, parse_vector_points};
use crate::view::IntRect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOnPathProblem {
    NoPath,
    NoText,
    NoMeasure,
    NoFrames,
}

const NOTICE_TEXT: u32 = 0xFFFF_D54F;
const EDITOR_MODES: usize = 4;
const EDITOR_MODE_OF: [i32; EDITOR_MODES] = [
    VectorEditor::DRAG,
    VectorEditor::LINE,
    VectorEditor::BEZIER,
    VectorEditor::DELETE,
];

pub fn text_on_path_problem_text(problem: TextOnPathProblem) -> &'static str {
    match problem {
        TextOnPathProblem::NoPath => "Draw a path, or give the line a vector clip",
        TextOnPathProblem::NoText => "No text to place",
        TextOnPathProblem::NoMeasure => "Text can\u{2019}t be measured here",
        TextOnPathProblem::NoFrames => "Slide needs the video\u{2019}s frames",
    }
}

fn format_number(value: f64) -> String {
    let mut s = format!("{value:.1}");
    if let Some(stripped) = s.strip_suffix(".0") {
        s.truncate(stripped.len());
    }
    s
}

fn target_line(host: &dyn VisualHost) -> Option<Line> {
    let session = host.session()?;
    let active = host.active_line()?;
    if let Some(draft) = session.draft_record()
        && draft.id == active
    {
        return Some(draft);
    }
    session.document().line(active).map(|l| (**l).clone())
}

fn same_path_geometry(a: &[VectorPoint], b: &[VectorPoint]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b)
        .all(|(x, y)| x.x == y.x && x.y == y.y && x.kind == y.kind && x.start == y.start)
}

fn path_from_vector_points(points: &[VectorPoint], divisor: f64) -> Path {
    let mut path = Path::default();
    let k = if divisor > 0.0 { 1.0 / divisor } else { 1.0 };
    let mut bezier: Vec<Point> = Vec::new();
    let mut spline: Vec<Point> = Vec::new();
    let flush_bezier = |path: &mut Path, bezier: &mut Vec<Point>| {
        let mut at = 0;
        while at + 2 < bezier.len() {
            path.cubic_to(bezier[at], bezier[at + 1], bezier[at + 2]);
            at += 3;
        }
        bezier.clear();
    };
    let flush_spline = |path: &mut Path, spline: &mut Vec<Point>| {
        if !spline.is_empty() {
            path.spline_to(spline);
            spline.clear();
        }
    };
    for pos in points {
        let pt = Point {
            x: f64::from(pos.x) * k,
            y: f64::from(pos.y) * k,
        };
        if !bezier.is_empty() && !pos.start {
            bezier.push(pt);
            continue;
        }
        if !spline.is_empty() && !pos.start {
            spline.push(pt);
            continue;
        }
        flush_spline(&mut path, &mut spline);
        if pos.kind != 'b' {
            flush_bezier(&mut path, &mut bezier);
        }
        match pos.kind {
            'm' => path.move_to(pt),
            'l' => path.line_to(pt),
            'b' => bezier.push(pt),
            's' => spline.push(pt),
            _ => {}
        }
    }
    flush_bezier(&mut path, &mut bezier);
    flush_spline(&mut path, &mut spline);
    path
}

fn apply_measure_tags(
    style: &mut TextMeasureStyle,
    tags: &[transform::DrawingTag],
    from: usize,
    to: usize,
) {
    for t in &tags[from..=to.min(tags.len().saturating_sub(1))] {
        match t.name.as_str() {
            "fs" => style.font_size = parse_c_double(&t.value).unwrap_or(0.0),
            "fsp" => style.spacing = parse_c_double(&t.value).unwrap_or(0.0),
            "fscx" => style.scale_x = parse_c_double(&t.value).unwrap_or(0.0),
            "fscy" => style.scale_y = parse_c_double(&t.value).unwrap_or(0.0),
            "fn" => style.font_family = t.value.clone(),
            "b" => style.bold = t.value == "1",
            "i" => style.italic = t.value == "1",
            _ => {}
        }
    }
}

fn tagged_text_width(measure: &dyn TextMeasurePort, style: &StyleValues, raw: &str) -> f64 {
    const NAMES: [&str; 7] = ["fscx", "fscy", "fsp", "fs", "fn", "b", "i"];
    let mut cur = style.to_text_measure_style();
    let tags = transform::parse_drawing_tags(raw, &NAMES, true);
    let mut width = 0.0_f32;
    let mut start = 0;
    for (i, t) in tags.iter().enumerate() {
        if t.name != "plain" {
            continue;
        }
        if i > 0 {
            apply_measure_tags(&mut cur, &tags, start, i - 1);
        }
        let Some(e) = measure.measure(&cur, &t.value) else {
            return 0.0;
        };
        width += e.width as f32;
        start = i + 1;
    }
    f64::from(width)
}

#[derive(Default)]
struct UnitsCache {
    text: Vec<u8>,
    style: StyleValues,
    rotate: bool,
    font_reloads: u64,
    session_revision: u64,
    had_draft: bool,
    line_id: Option<LineId>,
    units: Vec<Unit>,
    valid: bool,
}

struct EditorBridge<'a> {
    host: &'a mut dyn VisualHost,
    applied: bool,
}

impl VectorCallbacks for EditorBridge<'_> {
    fn apply(&mut self, _points: &[VectorPoint], _commit: bool) {
        self.applied = true;
    }

    fn bell(&mut self) {
        self.host.bell();
    }

    fn notice(&mut self, notice: ToolNotice) {
        self.host.notice(notice);
    }
}

pub struct TextOnPathTool {
    editor: VectorEditor,
    divisor: f64,
    options: Options,
    slide: bool,
    every: i32,
    target: Option<LineId>,
    problem: Option<TextOnPathProblem>,
    overflow: f64,
    preview: Vec<Line>,
    copies: Vec<Replacement>,
    units_cache: UnitsCache,
    before_scratch: Vec<VectorPoint>,
}

impl Default for TextOnPathTool {
    fn default() -> Self {
        Self::new()
    }
}

impl TextOnPathTool {
    pub fn new() -> Self {
        Self {
            editor: VectorEditor::new(),
            divisor: 1.0,
            options: Options::default(),
            slide: false,
            every: 1,
            target: None,
            problem: None,
            overflow: 0.0,
            preview: Vec::new(),
            copies: Vec::new(),
            units_cache: UnitsCache::default(),
            before_scratch: Vec::new(),
        }
    }

    pub fn problem(&self) -> Option<TextOnPathProblem> {
        self.problem
    }

    pub fn overflow(&self) -> f64 {
        self.overflow
    }

    pub fn line_count(&self) -> usize {
        self.copies.len()
    }

    pub fn editor(&mut self) -> &mut VectorEditor {
        &mut self.editor
    }

    #[inline]
    fn frame(&self, host: &dyn VisualHost) -> VectorFrame {
        let v = host.view();
        let (cw, ch) = v.coeff_wh();
        VectorFrame {
            unit: v.device_pixel_ratio() as f32 * host.handle_scale(),
            coeff_w: if self.divisor == 1.0 {
                cw
            } else {
                (f64::from(cw) * self.divisor) as f32
            },
            coeff_h: if self.divisor == 1.0 {
                ch
            } else {
                (f64::from(ch) * self.divisor) as f32
            },
            zoom_move: v.zoom_move(),
            zoom_scale: v.zoom_scale(),
            video_rect: v.video_rect(),
            ..VectorFrame::default()
        }
    }

    fn refresh(&mut self, host: &dyn VisualHost) {
        self.preview.clear();
        self.copies.clear();
        self.overflow = 0.0;
        self.problem = None;
        let Some(line) = target_line(host) else {
            self.target = None;
            return;
        };
        self.target = Some(line.id);
        let path = path_from_vector_points(&self.editor.points, self.divisor);
        if path.is_empty() {
            self.problem = Some(TextOnPathProblem::NoPath);
            return;
        }
        let Some(measure) = host.text_measure() else {
            self.problem = Some(TextOnPathProblem::NoMeasure);
            return;
        };
        let font_reloads = host.font_reloads();
        let session = host.session().unwrap();
        let revision = session.revision();
        let has_draft = session.draft_line() == Some(line.id);

        let fast_hit = self.units_cache.valid
            && self.units_cache.rotate == self.options.rotate
            && self.units_cache.font_reloads == font_reloads
            && self.units_cache.session_revision == revision
            && self.units_cache.line_id == Some(line.id)
            && !has_draft
            && !self.units_cache.had_draft;

        if !fast_hit {
            let ctx = Context::from_host(host, true);
            let style = transform::line_style(&ctx, &line.style);
            if !self.units_cache.valid
                || self.units_cache.text != line.text
                || self.units_cache.style != style
                || self.units_cache.rotate != self.options.rotate
                || self.units_cache.font_reloads != font_reloads
            {
                let text_str = String::from_utf8_lossy(&line.text);
                self.units_cache.units = text_on_path::units(
                    &text_str,
                    |raw| tagged_text_width(measure, &style, raw),
                    self.options.rotate,
                );
                self.units_cache.text = line.text.clone();
                self.units_cache.style = style;
                self.units_cache.rotate = self.options.rotate;
                self.units_cache.font_reloads = font_reloads;
                self.units_cache.valid = true;
            }
            self.units_cache.session_revision = revision;
            self.units_cache.had_draft = has_draft;
            self.units_cache.line_id = Some(line.id);
        }

        let units = &self.units_cache.units;
        if units.iter().all(|u| u.space) {
            self.problem = Some(TextOnPathProblem::NoText);
            return;
        }
        let rotate = self.options.rotate;
        let copies = &mut self.copies;
        let overflow = &mut self.overflow;
        let mut add = |layout: Layout, start: Option<DocumentTime>, end: Option<DocumentTime>| {
            *overflow = overflow.max(layout.overflow);
            for glyph in &layout.glyphs {
                copies.push(Replacement {
                    text: glyph_text(&units[glyph.unit], glyph, rotate).into_bytes(),
                    start,
                    end,
                });
            }
        };
        if !self.slide {
            add(place(&path, units, &self.options, None), None, None);
        } else {
            let timebase = host.timebase();
            const US_PER_MS: i64 = 1000;
            let start_ms = (line.start.value.microseconds() / US_PER_MS) as i32;
            let end_ms = (line.end.value.microseconds() / US_PER_MS) as i32;
            let first = if timebase.is_empty() {
                0
            } else {
                timebase.frame_at(start_ms)
            };
            let last = if timebase.is_empty() {
                0
            } else {
                timebase.frame_at(end_ms)
            };
            let steps = slide_steps(last - first, self.every);
            if steps == 0 {
                self.problem = Some(TextOnPathProblem::NoFrames);
                return;
            }
            for j in 0..steps {
                let u = if steps > 1 {
                    f64::from(j) / f64::from(steps - 1)
                } else {
                    0.0
                };
                let at = |frame: i32| {
                    DocumentTime::from_microseconds(
                        i64::from(timebase.start_time_for(frame)) * US_PER_MS,
                    )
                };
                let start = if j == 0 {
                    line.start.value
                } else {
                    at(first + j * self.every)
                };
                let end = if j + 1 == steps {
                    line.end.value
                } else {
                    at(first + (j + 1) * self.every)
                };
                add(
                    place(&path, units, &self.options, Some(u)),
                    Some(start),
                    Some(end),
                );
            }
        }
        self.preview.reserve(self.copies.len());
        for copy in &self.copies {
            let mut shown = line.clone();
            shown.comment = false;
            shown.text = copy.text.clone();
            shown.start.value = copy.start.unwrap_or(line.start.value);
            shown.end.value = copy.end.unwrap_or(line.end.value);
            self.preview.push(shown);
        }
    }

    pub fn apply(&mut self, host: &mut dyn VisualHost) -> bool {
        self.refresh(host);
        let Some(target) = self.target else {
            host.bell();
            if let Some(p) = self.problem {
                host.notice(ToolNotice::TextOnPathProblem(p));
            }
            return false;
        };
        if self.problem.is_some() || self.copies.is_empty() {
            host.bell();
            if let Some(p) = self.problem {
                host.notice(ToolNotice::TextOnPathProblem(p));
            }
            return false;
        }
        if host
            .begin_gesture(
                vec![target],
                family_info(Family::TextOnPath).history.to_owned(),
            )
            .is_err()
        {
            host.bell();
            return false;
        }
        if let Some(gesture) = host.gesture_mut() {
            gesture.stage_replacement(target, self.copies.clone());
        }
        let done = host.commit_gesture().is_ok();
        if done {
            self.editor.points.clear();
            self.refresh(host);
        }
        host.tool_changed();
        done
    }
}

impl VisualTool for TextOnPathTool {
    fn family(&self) -> Family {
        Family::TextOnPath
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.editor.end_drag();
        self.editor.points.clear();
        self.divisor = 1.0;
        if let Some(line) = target_line(host) {
            let text = String::from_utf8_lossy(&line.text);
            let read = read_vector(&text);
            self.divisor = f64::from(read.divisor);
            self.editor.points = parse_vector_points(&read.body);
            self.editor.normalise_first();
        }
        self.refresh(host);
        host.tool_changed();
    }

    fn selected(&mut self, host: &mut dyn VisualHost) {
        self.reset(host);
    }

    fn targets_changed(&mut self, host: &mut dyn VisualHost) {
        let active = host.active_line();
        if active != self.target {
            self.reset(host);
        }
    }

    #[inline]
    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        if event.kind == PointerKind::Wheel {
            if event.control || event.wheel_steps == 0 {
                return;
            }
            self.editor.wheel(event.wheel_steps);
            host.tool_changed();
            return;
        }
        if event.kind == PointerKind::Move && !self.editor.stroking() {
            if !event.left_down && !self.editor.selecting() {
                let v = host.view();
                let (cw, ch) = v.coeff_wh();
                let frame = VectorFrame {
                    unit: v.device_pixel_ratio() as f32 * host.handle_scale(),
                    coeff_w: if self.divisor == 1.0 {
                        cw
                    } else {
                        (f64::from(cw) * self.divisor) as f32
                    },
                    coeff_h: if self.divisor == 1.0 {
                        ch
                    } else {
                        (f64::from(ch) * self.divisor) as f32
                    },
                    zoom_move: v.zoom_move(),
                    zoom_scale: v.zoom_scale(),
                    ..VectorFrame::default()
                };
                self.editor.hover_move(event.x, event.y, &frame);
                host.tool_changed();
                return;
            }
            if event.left_down && self.editor.selecting() && self.editor.grabbed() == -1 {
                let v = host.view();
                let (cw, ch) = v.coeff_wh();
                let frame = VectorFrame {
                    coeff_w: if self.divisor == 1.0 {
                        cw
                    } else {
                        (f64::from(cw) * self.divisor) as f32
                    },
                    coeff_h: if self.divisor == 1.0 {
                        ch
                    } else {
                        (f64::from(ch) * self.divisor) as f32
                    },
                    zoom_move: v.zoom_move(),
                    zoom_scale: v.zoom_scale(),
                    ..VectorFrame::default()
                };
                self.editor.update_selection_drag(event.x, event.y, &frame);
                host.tool_changed();
                return;
            }
        }
        let may_change_geometry = !(event.kind == PointerKind::Move
            && ((!event.left_down && !self.editor.stroking()) || self.editor.selecting()));
        if may_change_geometry {
            self.before_scratch.clear();
            self.before_scratch.extend_from_slice(&self.editor.points);
        }
        let frame = self.frame(host);
        let applied = {
            let mut bridge = EditorBridge {
                host,
                applied: false,
            };
            self.editor.pointer_with(event, &frame, &mut bridge);
            bridge.applied
        };
        if may_change_geometry {
            self.editor.normalise_first();
            if applied || !same_path_geometry(&self.before_scratch, &self.editor.points) {
                self.refresh(host);
            }
        }
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        if !event.control && !event.alt && matches!(event.key, keys::RETURN | keys::ENTER) {
            return !self.copies.is_empty();
        }
        nudge_direction(event, false).is_some()
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        if matches!(event.key, keys::RETURN | keys::ENTER) {
            if !self.takes_key(event) {
                return false;
            }
            if !event.release {
                let _ = self.apply(host);
            }
            return true;
        }
        if event.release {
            return is_arrow_key(event.key);
        }
        let frame = self.frame(host);
        let (used, applied) = {
            let mut bridge = EditorBridge {
                host,
                applied: false,
            };
            let used = self.editor.key(event, &frame, &mut bridge);
            (used, bridge.applied)
        };
        self.editor.normalise_first();
        if used || applied {
            self.refresh(host);
            host.tool_changed();
        }
        used
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        self.editor.draw(&mut out, &self.frame(host));
        let video = host.view().video_rect();
        let notice = if let Some(problem) = self.problem
            && problem != TextOnPathProblem::NoPath
        {
            Some(text_on_path_problem_text(problem))
        } else if self.overflow >= 0.5 {
            Some("The text is longer than the path. The last graphemes continue along its end.")
        } else {
            None
        };
        if let Some(notice) = notice {
            let (w, h) = host.measure_label(notice);
            let margin = (12.0 * out.unit) as i32;
            out.texts.push(OverlayText {
                rect: IntRect::new(
                    video.left + margin,
                    video.bottom - margin - h,
                    video.left + margin + w,
                    video.bottom - margin,
                ),
                text: notice.to_owned(),
                argb: NOTICE_TEXT,
                outline: true,
                pixel_size: 0,
            });
        }
        out
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        let mut out = Vec::new();
        out.push(ToolValue {
            name: "offset".to_owned(),
            label: "Offset".to_owned(),
            text: format_number(self.options.offset),
            editable: true,
            unit: "px".to_owned(),
            ..ToolValue::default()
        });
        if self.slide {
            out.push(ToolValue {
                name: "every".to_owned(),
                label: "Frames a step".to_owned(),
                text: format_number(f64::from(self.every)),
                editable: true,
                ..ToolValue::default()
            });
        }
        if self.overflow >= 0.5 {
            out.push(ToolValue {
                name: "overflow".to_owned(),
                label: "Past the end".to_owned(),
                text: format_number(self.overflow),
                unit: "px".to_owned(),
                ..ToolValue::default()
            });
        }
        out.push(ToolValue {
            name: "lines".to_owned(),
            label: "Lines".to_owned(),
            text: self.line_count().to_string(),
            ..ToolValue::default()
        });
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
        if name == "offset" {
            self.options.offset = value;
        } else if name == "every" && value >= 1.0 {
            self.every = value.round() as i32;
        } else {
            return false;
        }
        self.refresh(host);
        host.tool_changed();
        true
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        let mut out = Vec::new();
        const POINTS: [(&str, &str); EDITOR_MODES] = [
            ("vector-drag", "Move points"),
            ("vector-line", "Add line"),
            ("vector-bezier", "Add B\u{00e9}zier curve"),
            ("vector-delete", "Delete point"),
        ];
        for (i, (icon, label)) in POINTS.iter().enumerate() {
            out.push(ToolOption {
                name: format!("mode{i}"),
                icon_role: (*icon).to_owned(),
                tooltip_key: (*label).to_owned(),
                checked: self.editor.mode == EDITOR_MODE_OF[i],
                group: "Points".to_owned(),
                ..ToolOption::default()
            });
        }
        const ALIGNS: [(Align, &str, &str); 4] = [
            (Align::Left, "align-left", "Left"),
            (Align::Centre, "align-center", "Centre"),
            (Align::Right, "align-right", "Right"),
            (Align::Spread, "distribute-horizontal", "Spread"),
        ];
        for (i, (align, icon, label)) in ALIGNS.iter().enumerate() {
            out.push(ToolOption {
                name: format!("align{i}"),
                icon_role: (*icon).to_owned(),
                tooltip_key: (*label).to_owned(),
                checked: self.options.align == *align,
                enabled: !self.slide,
                group: "Layout".to_owned(),
                ..ToolOption::default()
            });
        }
        for (name, icon, label, on) in [
            ("rotate", "tool-rotate-z", "Rotate", self.options.rotate),
            ("reverse", "swap-lines", "Reverse", self.options.reverse),
            ("slide", "media-play", "Slide", self.slide),
        ] {
            out.push(ToolOption {
                name: name.to_owned(),
                icon_role: icon.to_owned(),
                tooltip_key: label.to_owned(),
                checked: on,
                group: "Layout".to_owned(),
                ..ToolOption::default()
            });
        }
        out.push(ToolOption {
            name: "apply".to_owned(),
            kind: ToolOptionKind::Action,
            icon_role: "commit".to_owned(),
            tooltip_key: "Apply".to_owned(),
            enabled: !self.copies.is_empty(),
            after_values: true,
            ..ToolOption::default()
        });
        out
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if name == "apply" {
            return self.apply(host);
        }
        if let Some(digit) = name.strip_prefix("mode")
            && digit.len() == 1
        {
            let idx = (digit.as_bytes()[0] as i32) - (b'0' as i32);
            if idx < 0 || idx as usize >= EDITOR_MODES {
                return false;
            }
            self.editor.mode = EDITOR_MODE_OF[idx as usize];
        } else if let Some(digit) = name.strip_prefix("align")
            && digit.len() == 1
        {
            self.options.align = match digit.as_bytes()[0] {
                b'0' => Align::Left,
                b'1' => Align::Centre,
                b'2' => Align::Right,
                b'3' => Align::Spread,
                _ => return false,
            };
        } else {
            match name {
                "rotate" => self.options.rotate = value != 0,
                "reverse" => self.options.reverse = value != 0,
                "slide" => self.slide = value != 0,
                _ => return false,
            }
        }
        self.refresh(host);
        host.tool_changed();
        true
    }

    fn has_pending(&self) -> bool {
        !self.copies.is_empty()
    }

    fn cancel_pending(&mut self, host: &mut dyn VisualHost) -> bool {
        if self.copies.is_empty() {
            return false;
        }
        self.editor.points.clear();
        self.refresh(host);
        host.tool_changed();
        true
    }

    fn preview_lines(&self, _host: &dyn VisualHost) -> Vec<Line> {
        self.preview.clone()
    }

    fn hidden_lines(&self, _host: &dyn VisualHost) -> Vec<LineId> {
        if self.copies.is_empty() {
            return Vec::new();
        }
        self.target.into_iter().collect()
    }
}
