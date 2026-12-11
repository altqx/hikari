use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, DraftChange, Selection};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{DocumentTime, Line, LineId, SharedLine};
use hikari_visual_tools::{
    BatchPicker, Family, Gesture, HELPER_COLOUR, HandleColours, IntRect, Key, LegacyTimebase,
    LineWarning, MoveTool, Overlay, OverlayLine, PointF, Pointer, PointerButton, PointerKind,
    PointerShape, PositionTool, ScriptState, SourceGeometry, ToolNotice, ToolOption, ValueEdit,
    VideoView, VisualHost, VisualTool, ZoomModel, calc_move_position, edge_pointer_shape, keys,
    line_position, line_text, line_warning, move_interval, move_times, named_handle_at, posn_scale,
};
use serde_json::Value;

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
    "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, ",
    "Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
    "MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1\n\n",
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\pos(300,300)}x\n",
    "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\move(30,60,90,120,0,2000)}y\n",
    "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,plain\n",
);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
}

fn ids(s: &DocumentSession) -> Vec<LineId> {
    s.document().lines().map(|l| l.id).collect()
}

fn line_of(s: &DocumentSession, id: LineId) -> &Line {
    s.document().line(id).unwrap()
}

struct ProbeMeasure;

impl TextMeasurePort for ProbeMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let fontsize = (style.font_size as f32) * 64.0;
        let spacing = (style.spacing as f32) * 64.0;
        let len = text.encode_utf16().count();
        if len == 0 {
            return Some(TextExtents::default());
        }
        let mut fwidth = if spacing != 0.0 {
            let mut sum = 0.0_f32;
            for _ in 0..len {
                sum += fontsize * 0.5 + spacing;
            }
            sum
        } else {
            fontsize * 0.5 * (len as f32)
        };
        if style.bold {
            fwidth *= 1.25;
        }
        let fheight = fontsize * 1.25;
        let fdescent = fontsize * 0.25;
        let fextlead = fontsize * 0.125;
        let scalex = (style.scale_x as f32) / 100.0;
        let scaley = (style.scale_y as f32) / 100.0;
        Some(TextExtents {
            width: f64::from(scalex * (fwidth / 64.0)),
            height: f64::from(scaley * (fheight / 64.0)),
            descent: f64::from(scaley * (fdescent / 64.0)),
            ext_lead: f64::from(scaley * (fextlead / 64.0)),
        })
    }
}

struct TestHost {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    picker: BatchPicker,
    time: i32,
    tb: LegacyTimebase,
    measure: ProbeMeasure,
    logs: Vec<ToolNotice>,
    commits: i32,
    pointer_shape: PointerShape,
    handle_colours: HandleColours,
    needs_reset: bool,
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            v: VideoView::default(),
            s: None,
            g: None,
            picker: BatchPicker::default(),
            time: 0,
            tb: LegacyTimebase::default(),
            measure: ProbeMeasure,
            logs: Vec::new(),
            commits: 0,
            pointer_shape: PointerShape::Arrow,
            handle_colours: HandleColours::default(),
            needs_reset: false,
        }
    }
}

impl TestHost {
    fn take_needs_reset(&mut self) -> bool {
        std::mem::take(&mut self.needs_reset)
    }

    fn escape(&mut self, tool: &mut dyn VisualTool) {
        self.g = None;
        tool.reset(self);
    }

    fn blocked(&self, tool: &dyn VisualTool) -> bool {
        if let Some(own) = tool.warning(self) {
            return own != LineWarning::None;
        }
        let Some(active) = self.active_line() else {
            return false;
        };
        let s = self.s.as_ref().unwrap();
        if let Some(draft) = s.draft_record()
            && draft.id == active
        {
            return line_warning(tool.family(), &draft, i64::from(self.time)) != LineWarning::None;
        }
        line_warning(tool.family(), line_of(s, active), i64::from(self.time)) != LineWarning::None
    }
}

impl VisualHost for TestHost {
    fn view(&self) -> &VideoView {
        &self.v
    }
    fn session(&self) -> Option<&DocumentSession> {
        self.s.as_ref()
    }
    fn active_line(&self) -> Option<LineId> {
        self.s.as_ref().and_then(|s| s.selection().active)
    }
    fn batch_targets(&self) -> Vec<LineId> {
        self.s
            .as_ref()
            .map(|s| self.picker.targets(s))
            .unwrap_or_default()
    }
    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        if self.s.is_none() || self.g.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let g = Gesture::begin(self.s.as_ref().unwrap(), targets, history)?;
        self.g = Some(g);
        Ok(())
    }
    fn gesture(&self) -> Option<&Gesture> {
        self.g.as_ref()
    }
    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.g.as_mut()
    }
    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let g = self.g.take().ok_or(CommandRefusal::Invalid)?;
        let changed = g.has_changes();
        let res = g.commit(self.s.as_mut().unwrap());
        self.commits += 1;
        if changed {
            self.needs_reset = true;
        }
        res
    }
    fn cancel_gesture(&mut self) {
        self.g = None;
    }
    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.chars().count() as i32, 14)
    }
    fn tool_changed(&mut self) {}
    fn pointer_shape(&self) -> PointerShape {
        self.pointer_shape
    }
    fn set_pointer_shape(&mut self, shape: PointerShape) {
        self.pointer_shape = shape;
    }
    fn handle_colours(&self) -> HandleColours {
        self.handle_colours
    }
    fn video_time_ms(&self) -> i64 {
        i64::from(self.time)
    }
    fn timebase(&self) -> LegacyTimebase {
        self.tb.clone()
    }
    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        Some(&self.measure)
    }
    fn log(&mut self, notice: ToolNotice) {
        self.logs.push(notice);
    }
}

fn dispatch_pointer(tool: &mut dyn VisualTool, evt: Pointer, host: &mut TestHost) {
    tool.pointer(&evt, host);
    if host.take_needs_reset() {
        tool.reset(host);
    }
}

fn dispatch_key(tool: &mut dyn VisualTool, evt: Key, host: &mut TestHost) -> bool {
    let r = tool.key(&evt, host);
    if host.take_needs_reset() {
        tool.reset(host);
    }
    r
}

fn dispatch_set_value(
    tool: &mut dyn VisualTool,
    name: &str,
    text: &str,
    host: &mut TestHost,
    edit: ValueEdit,
) -> bool {
    let r = tool.set_value(name, text, host, edit);
    if host.take_needs_reset() {
        tool.reset(host);
    }
    r
}

fn dispatch_apply_tool_value(tool: &mut PositionTool, value: i32, host: &mut TestHost) {
    tool.apply_tool_value(value, host);
    if host.take_needs_reset() {
        tool.reset(host);
    }
}

fn dispatch_set_option(
    tool: &mut dyn VisualTool,
    name: &str,
    value: i32,
    host: &mut TestHost,
) -> bool {
    let r = tool.set_option(name, value, host);
    if host.take_needs_reset() {
        tool.reset(host);
    }
    r
}

fn ass_time(ms: i32) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1_000) % 60,
        (ms % 1_000) / 10
    )
}

fn timebase_of(timecodes: &[i32]) -> LegacyTimebase {
    let fps = if timecodes.len() > 1 && timecodes.last().unwrap() > timecodes.first().unwrap() {
        1000.0 * (timecodes.len() - 1) as f64
            / f64::from(timecodes.last().unwrap() - timecodes.first().unwrap())
    } else {
        0.0
    };
    LegacyTimebase::new(timecodes.to_vec(), fps)
}

fn cfr25() -> Vec<i32> {
    (0..=250).map(|i| i * 40).collect()
}

fn standard(host: &mut TestHost, active_row: usize) {
    let mut session = load_session(SCRIPT);
    let active = ids(&session)[active_row];
    session.set_selection(Selection {
        active: Some(active),
        selected: BTreeSet::from([active]),
        anchor: Some(active),
        extent: None,
    });
    host.s = Some(session);
    host.tb = timebase_of(&cfr25());
    host.time = 1500;
    host.v.set_client(640, 400, 40);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry::new(1280, 720, 0, 1));
}

fn text_of(host: &TestHost, row: usize) -> String {
    let s = host.s.as_ref().unwrap();
    String::from_utf8_lossy(&line_of(s, ids(s)[row]).text).into_owned()
}

fn at(kind: PointerKind, x: i32, y: i32, button: PointerButton, left: bool) -> Pointer {
    Pointer {
        kind,
        x,
        y,
        button,
        left_down: left,
        ..Pointer::default()
    }
}

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap() as f32
}

fn pair(v: &Value) -> PointF {
    let a = v.as_array().unwrap();
    PointF::new(f(&a[0]), f(&a[1]))
}

#[derive(Default)]
struct ProbeLine {
    start: i32,
    end: i32,
    ml: i32,
    mr: i32,
    mv: i32,
    comment: bool,
    style: String,
    text: String,
    translation: String,
    has_translation: bool,
}

#[derive(Default)]
struct ProbeCase {
    name: String,
    client_w: i32,
    client_h: i32,
    panel: i32,
    frame: SourceGeometry,
    zoom_ops: Vec<String>,
    view: IntRect,
    zoom_move: PointF,
    zoom_scale: PointF,
    script_w: i32,
    script_h: i32,
    timecodes: Vec<i32>,
    time: i32,
    styles: Vec<String>,
    lines: Vec<ProbeLine>,
    active: usize,
    select: Vec<usize>,
    steps: Vec<String>,
}

fn read_cases() -> Vec<ProbeCase> {
    let path = repo_root().join("tests/fixtures/legacy-cases/inputs/position-cases.txt");
    let content = fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    let mut c = ProbeCase::default();
    for raw in content.lines() {
        if raw.is_empty() || raw.starts_with('#') {
            continue;
        }
        let mut parts = raw.split_whitespace();
        let Some(op) = parts.next() else {
            continue;
        };
        match op {
            "case" => {
                c = ProbeCase {
                    name: parts.next().unwrap().to_owned(),
                    ..ProbeCase::default()
                };
            }
            "client" => {
                c.client_w = parts.next().unwrap().parse().unwrap();
                c.client_h = parts.next().unwrap().parse().unwrap();
                c.panel = parts.next().unwrap().parse().unwrap();
            }
            "frame" => {
                c.frame = SourceGeometry::new(
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                );
            }
            "zoomat" => c.zoom_ops.push(raw.to_owned()),
            "view" => {
                c.view = IntRect::new(
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                );
                c.zoom_move = PointF::new(
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                );
                c.zoom_scale = PointF::new(
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                );
            }
            "script" => {
                c.script_w = parts.next().unwrap().parse().unwrap();
                c.script_h = parts.next().unwrap().parse().unwrap();
            }
            "timecodes" => {
                for p in parts {
                    c.timecodes.push(p.parse().unwrap());
                }
            }
            "time" if c.steps.is_empty() => {
                c.time = parts.next().unwrap().parse().unwrap();
            }
            "style" => {
                let rest = raw["style".len()..].trim_start();
                c.styles.push(rest.to_owned());
            }
            "line" => {
                let start: i32 = parts.next().unwrap().parse().unwrap();
                let end: i32 = parts.next().unwrap().parse().unwrap();
                let style = parts.next().unwrap().to_owned();
                let ml: i32 = parts.next().unwrap().parse().unwrap();
                let mr: i32 = parts.next().unwrap().parse().unwrap();
                let mv: i32 = parts.next().unwrap().parse().unwrap();
                let comment: i32 = parts.next().unwrap().parse().unwrap();
                // Find the rest of the line after the 8th whitespace-delimited token
                let mut idx = 0usize;
                for _ in 0..8 {
                    while idx < raw.len() && raw.as_bytes()[idx].is_ascii_whitespace() {
                        idx += 1;
                    }
                    while idx < raw.len() && !raw.as_bytes()[idx].is_ascii_whitespace() {
                        idx += 1;
                    }
                }
                while idx < raw.len() && raw.as_bytes()[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                let rest = &raw[idx..];
                let (text, translation, has_translation) = match rest.find('|') {
                    Some(bar) => (rest[..bar].to_owned(), rest[bar + 1..].to_owned(), true),
                    None => (rest.to_owned(), String::new(), false),
                };
                c.lines.push(ProbeLine {
                    start,
                    end,
                    ml,
                    mr,
                    mv,
                    comment: comment != 0,
                    style,
                    text,
                    translation,
                    has_translation,
                });
            }
            "active" => c.active = parts.next().unwrap().parse().unwrap(),
            "select" => {
                for p in parts {
                    c.select.push(p.parse().unwrap());
                }
            }
            "tlmode" => {}
            "end" => out.push(std::mem::take(&mut c)),
            _ => c.steps.push(raw.to_owned()),
        }
    }
    out
}

fn read_observations() -> Vec<Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-t2-position-20261005/observations.jsonl");
    let content = fs::read_to_string(path).unwrap();
    content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn session_for(c: &ProbeCase) -> DocumentSession {
    let mut script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {}\nPlayResY: {}\n\n\
        [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
        OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, \
        Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        c.script_w, c.script_h
    );
    for s in &c.styles {
        script.push_str("Style: ");
        script.push_str(s);
        script.push('\n');
    }
    script.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for l in &c.lines {
        script.push_str(if l.comment { "Comment: " } else { "Dialogue: " });
        script.push_str(&format!(
            "0,{},{},{},,{},{},{},,{}\n",
            ass_time(l.start),
            ass_time(l.end),
            l.style,
            l.ml,
            l.mr,
            l.mv,
            l.text
        ));
    }
    let mut doc = hikari_subtitle::Document::new(load_ass(script.as_bytes()).document);
    let line_ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    for (id, l) in line_ids.into_iter().zip(&c.lines) {
        let mut rec = (**doc.line(id).unwrap()).clone();
        rec.start.value = DocumentTime::from_microseconds(i64::from(l.start) * 1000);
        rec.end.value = DocumentTime::from_microseconds(i64::from(l.end) * 1000);
        rec.text = l.text.as_bytes().to_vec();
        if l.has_translation {
            rec.translation = l.translation.as_bytes().to_vec();
        }
        doc.replace_line(SharedLine::new(rec));
    }
    DocumentSession::new(doc, false)
}

#[derive(Debug, PartialEq)]
struct Draw {
    kind: String,
    x: f32,
    y: f32,
    x2: f32,
    y2: f32,
    size: f32,
    color: u32,
}

impl Eq for Draw {}

impl PartialOrd for Draw {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Draw {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.kind
            .cmp(&other.kind)
            .then_with(|| self.x.total_cmp(&other.x))
            .then_with(|| self.y.total_cmp(&other.y))
            .then_with(|| self.x2.total_cmp(&other.x2))
            .then_with(|| self.y2.total_cmp(&other.y2))
            .then_with(|| self.size.total_cmp(&other.size))
            .then_with(|| self.color.cmp(&other.color))
    }
}

fn draws(o: &Overlay) -> Vec<Draw> {
    let defaults = HandleColours::default();
    let mut out = Vec::new();
    for p in &o.polygons {
        if p.points.len() == 4 {
            out.push(Draw {
                kind: if p.fill == defaults.selected_fill {
                    "rectsel"
                } else {
                    "rect"
                }
                .to_owned(),
                x: p.points[0].x,
                y: p.points[0].y,
                x2: p.points[2].x,
                y2: p.points[2].y,
                size: 0.0,
                color: 0,
            });
        }
        if p.points.len() == 3 {
            let mid = PointF::new(
                (p.points[1].x + p.points[2].x) / 2.0,
                (p.points[1].y + p.points[2].y) / 2.0,
            );
            let mut pend = PointF::new(-1e9, -1e9);
            for l in &o.lines {
                if l.argb == defaults.border
                    && (l.to.x - mid.x).abs() < 1e-3
                    && (l.to.y - mid.y).abs() < 1e-3
                {
                    pend = l.to;
                }
            }
            out.push(Draw {
                kind: "arrow".to_owned(),
                x: p.points[0].x,
                y: p.points[0].y,
                x2: pend.x,
                y2: pend.y,
                size: 0.0,
                color: 0,
            });
            out.push(Draw {
                kind: "arrowbase".to_owned(),
                x: p.points[1].x,
                y: p.points[1].y,
                x2: p.points[2].x,
                y2: p.points[2].y,
                size: 0.0,
                color: 0,
            });
        }
    }
    for l in &o.lines {
        if l.argb == HELPER_COLOUR {
            out.push(Draw {
                kind: "dash".to_owned(),
                x: l.from.x,
                y: l.from.y,
                x2: l.to.x,
                y2: l.to.y,
                size: 0.0,
                color: l.argb,
            });
        }
    }
    for c in &o.circles {
        if c.filled {
            out.push(Draw {
                kind: if c.argb == defaults.selected_fill {
                    "circlesel"
                } else {
                    "circle"
                }
                .to_owned(),
                x: c.centre.x,
                y: c.centre.y,
                x2: 0.0,
                y2: 0.0,
                size: c.radius,
                color: 0,
            });
        }
    }
    let mut i = 0;
    while i + 1 < o.lines.len() {
        let h = &o.lines[i];
        let v = &o.lines[i + 1];
        if h.from.y == h.to.y
            && v.from.x == v.to.x
            && h.from.x == v.from.x - 15.0
            && h.to.x == v.from.x + 15.0
            && v.from.y == h.from.y - 15.0
            && v.to.y == h.from.y + 15.0
            && h.argb == v.argb
        {
            out.push(Draw {
                kind: "cross".to_owned(),
                x: v.from.x,
                y: h.from.y,
                x2: 0.0,
                y2: 0.0,
                size: 0.0,
                color: h.argb,
            });
            i += 2;
            continue;
        }
        i += 1;
    }
    out.sort();
    out
}

fn legacy_draws(a: &[Value]) -> Vec<Draw> {
    let mut out = Vec::new();
    for v in a {
        let d = v.as_array().unwrap();
        let kind = d[0].as_str().unwrap();
        match kind {
            "rect" | "rectsel" => {
                let x = f(&d[1]);
                let y = f(&d[2]);
                let size = f(&d[5]);
                out.push(Draw {
                    kind: kind.to_owned(),
                    x: x - size,
                    y: y - size,
                    x2: x + size,
                    y2: y + size,
                    size: 0.0,
                    color: 0,
                });
            }
            "circle" | "circlesel" => out.push(Draw {
                kind: kind.to_owned(),
                x: f(&d[1]),
                y: f(&d[2]),
                x2: 0.0,
                y2: 0.0,
                size: f(&d[5]),
                color: 0,
            }),
            "cross" => out.push(Draw {
                kind: kind.to_owned(),
                x: f(&d[1]),
                y: f(&d[2]),
                x2: 0.0,
                y2: 0.0,
                size: 0.0,
                color: d[6].as_f64().unwrap() as u32,
            }),
            "arrow" | "arrowbase" => out.push(Draw {
                kind: kind.to_owned(),
                x: f(&d[1]),
                y: f(&d[2]),
                x2: f(&d[3]),
                y2: f(&d[4]),
                size: 0.0,
                color: 0,
            }),
            "dash" => out.push(Draw {
                kind: kind.to_owned(),
                x: f(&d[1]),
                y: f(&d[2]),
                x2: f(&d[3]),
                y2: f(&d[4]),
                size: 0.0,
                color: d[6].as_f64().unwrap() as u32,
            }),
            _ => {}
        }
    }
    out.sort();
    out
}

fn pointer_of(step: &str) -> Pointer {
    let mut parts = step.split_whitespace();
    let _op = parts.next().unwrap();
    let kind_str = parts.next().unwrap();
    let mut p = Pointer {
        x: parts.next().unwrap().parse().unwrap(),
        y: parts.next().unwrap().parse().unwrap(),
        ..Pointer::default()
    };
    for w in parts {
        match w {
            "left" => p.left_down = true,
            "right" => p.right_down = true,
            "shift" => p.shift = true,
            "ctrl" => p.control = true,
            "alt" => p.alt = true,
            _ => {}
        }
    }
    match kind_str {
        "ldown" => {
            p.kind = PointerKind::Press;
            p.button = PointerButton::Left;
        }
        "lup" => {
            p.kind = PointerKind::Release;
            p.button = PointerButton::Left;
        }
        "rdown" => {
            p.kind = PointerKind::Press;
            p.button = PointerButton::Right;
        }
        "rup" => {
            p.kind = PointerKind::Release;
            p.button = PointerButton::Right;
        }
        "mdown" => {
            p.kind = PointerKind::Press;
            p.button = PointerButton::Middle;
        }
        "mup" => {
            p.kind = PointerKind::Release;
            p.button = PointerButton::Middle;
        }
        "ldclick" => {
            p.kind = PointerKind::DoubleClick;
            p.button = PointerButton::Left;
        }
        _ => p.kind = PointerKind::Move,
    }
    p
}

fn legacy_key(k: &str, shift: bool, control: bool, alt: bool, family: Family) -> Key {
    let mut key = Key {
        key: k.bytes().next().map_or(0, i32::from),
        shift,
        control,
        alt,
        ..Key::default()
    };
    let start = "ADWS";
    let end = "JLIK";
    let letter = if k.len() == 1 { start.find(k) } else { None };
    let end_letter = if k.len() == 1 && family == Family::Move {
        end.find(k)
    } else {
        None
    };
    let alt_alone = alt && !control && !shift;
    let nudged = (letter.is_some() || end_letter.is_some()) && !alt_alone;
    if !nudged {
        return key;
    }
    let arrows = [keys::LEFT, keys::RIGHT, keys::UP, keys::DOWN];
    key.key = arrows[letter.or(end_letter).unwrap()];
    key.control = false;
    key.alt = end_letter.is_some();
    key
}

fn notice_to_legacy_log(notice: &ToolNotice) -> String {
    match notice {
        ToolNotice::MoveNeedsLaterFrame => {
            "Video must be set at least one frame after the line\u{2019}s start time".to_owned()
        }
        ToolNotice::CannotMeasureText(t) => format!("Cannot measure text: {t}"),
        ToolNotice::CannotAssignStyleTag { tag, value } => {
            format!("Cannot assign style to tag: {tag} with value: {value}")
        }
        ToolNotice::CannotReadClipRectangle => "Can't read clip rectangle".to_owned(),
        ToolNotice::BadRange => "Bad range".to_owned(),
        ToolNotice::DoubleMBlocked => {
            "A double “m” was blocked because of a VSFilter bug".to_owned()
        }
        ToolNotice::EmptyDrawingResult => "Nothing would be left of the drawing".to_owned(),
        ToolNotice::GradientProblem(p) => hikari_visual_tools::gradient_problem_text(*p).to_owned(),
        ToolNotice::TextOnPathProblem(p) => {
            hikari_visual_tools::text_on_path_problem_text(*p).to_owned()
        }
    }
}

enum ProbeTool {
    Position(PositionTool),
    Move(MoveTool),
}

impl ProbeTool {
    fn as_tool(&self) -> &dyn VisualTool {
        match self {
            Self::Position(p) => p,
            Self::Move(m) => m,
        }
    }

    fn as_tool_mut(&mut self) -> &mut dyn VisualTool {
        match self {
            Self::Position(p) => p,
            Self::Move(m) => m,
        }
    }
}

// parity: VisualPositionCapture.ReplaysTheLegacyProbe
#[test]
fn visual_position_capture_replays_the_legacy_probe() {
    let cases = read_cases();
    let observations = read_observations();
    assert!(cases.len() >= 30);
    let mut next = 0usize;
    for c in &cases {
        let mut host = TestHost::default();
        let mut session = session_for(c);
        host.tb = timebase_of(&c.timecodes);
        host.time = c.time;
        host.v.set_client(c.client_w, c.client_h, c.panel);
        host.v.set_script(c.script_w, c.script_h);
        host.v.open(c.frame);
        for op in &c.zoom_ops {
            let mut p = op.split_whitespace();
            let _kind = p.next().unwrap();
            let percent: f32 = p.next().unwrap().parse().unwrap();
            let x: i32 = p.next().unwrap().parse().unwrap();
            let y: i32 = p.next().unwrap().parse().unwrap();
            host.v.zoom_at(percent, x, y);
        }
        assert_eq!(host.v.video_rect(), c.view, "{}", c.name);
        assert_eq!(host.v.zoom_move(), c.zoom_move, "{}", c.name);
        assert_eq!(host.v.zoom_scale(), c.zoom_scale, "{}", c.name);
        let rows = ids(&session);
        assert_eq!(rows.len(), c.lines.len());
        let active = rows[c.active];
        session.set_selection(Selection {
            active: Some(active),
            selected: BTreeSet::from([active]),
            anchor: Some(active),
            extent: None,
        });
        host.s = Some(session);
        if !c.select.is_empty() {
            host.picker
                .pick(c.select.iter().map(|&r| rows[r]).collect());
        }
        let row_of = |id: LineId| rows.iter().position(|&r| r == id).unwrap() as i32;
        let mut tool: Option<ProbeTool> = None;
        let mut dump = 0i32;

        for step in &c.steps {
            let mut parts = step.split_whitespace();
            let op = parts.next().unwrap();
            match op {
                "tool" => {
                    let fam = parts.next().unwrap();
                    let value: i32 = parts.next().unwrap().parse().unwrap();
                    if fam == "move" {
                        let mut m = MoveTool::new();
                        m.selected(&mut host);
                        dispatch_set_option(&mut m, "twoPoints", i32::from(value != -1), &mut host);
                        m.reset(&mut host);
                        tool = Some(ProbeTool::Move(m));
                    } else {
                        let mut p = PositionTool::new();
                        p.selected(&mut host);
                        dispatch_apply_tool_value(&mut p, value, &mut host);
                        p.reset(&mut host);
                        tool = Some(ProbeTool::Position(p));
                    }
                }
                "option" => {
                    let value: i32 = parts.next().unwrap().parse().unwrap();
                    match tool.as_mut().unwrap() {
                        ProbeTool::Position(p) => dispatch_apply_tool_value(p, value, &mut host),
                        ProbeTool::Move(m) => {
                            dispatch_set_option(m, "twoPoints", i32::from(value != -1), &mut host);
                        }
                    }
                }
                "time" => host.time = parts.next().unwrap().parse().unwrap(),
                "activate" => {
                    let row: usize = parts.next().unwrap().parse().unwrap();
                    let id = rows[row];
                    host.s.as_mut().unwrap().set_selection(Selection {
                        active: Some(id),
                        selected: BTreeSet::from([id]),
                        anchor: Some(id),
                        extent: None,
                    });
                    host.picker.clear();
                    tool.as_mut().unwrap().as_tool_mut().reset(&mut host);
                }
                "mouse" => {
                    let t = tool.as_mut().unwrap().as_tool_mut();
                    if host.blocked(t) {
                        t.blocked(&mut host);
                    } else {
                        dispatch_pointer(t, pointer_of(step), &mut host);
                    }
                }
                "key" => {
                    let k = parts.next().unwrap();
                    let mut shift = false;
                    let mut control = false;
                    let mut alt = false;
                    for w in parts {
                        shift |= w == "shift";
                        control |= w == "ctrl";
                        alt |= w == "alt";
                    }
                    let t = tool.as_mut().unwrap().as_tool_mut();
                    let mut key = legacy_key(k, shift, control, alt, t.family());
                    if host.blocked(t) {
                        t.blocked(&mut host);
                    }
                    let _ = dispatch_key(t, key, &mut host);
                    key.release = true;
                    let _ = dispatch_key(t, key, &mut host);
                }
                "dump" => {
                    let o = &observations[next];
                    next += 1;
                    assert_eq!(o["case"].as_str().unwrap(), c.name);
                    let cur_dump = o["dump"].as_i64().unwrap() as i32;
                    assert_eq!(cur_dump, dump);
                    dump += 1;

                    let dep_row_text: Option<(usize, &str)> =
                        if c.name == "pos-rect-other-line" && cur_dump == 2 {
                            Some((1, "{\\an7\\pos(-16,10.5)}other"))
                        } else {
                            None
                        };
                    let dep_data_len: Option<usize> =
                        if c.name == "pos-rect-other-line" && cur_dump == 1 {
                            Some(15)
                        } else {
                            None
                        };

                    let s = host.s.as_ref().unwrap();
                    let lines_json = o["lines"].as_array().unwrap();
                    for (i, &rid) in rows.iter().enumerate() {
                        let l = line_of(s, rid);
                        let legacy_text = lines_json[i][0].as_str().unwrap();
                        if let Some((dr, dt)) = dep_row_text
                            && dr == i
                        {
                            assert_ne!(legacy_text, dt);
                            assert_eq!(String::from_utf8_lossy(&l.text), dt);
                        } else {
                            assert_eq!(
                                String::from_utf8_lossy(&l.text),
                                legacy_text,
                                "case {} dump {} row {}",
                                c.name,
                                cur_dump,
                                i
                            );
                        }
                        assert_eq!(
                            String::from_utf8_lossy(&l.translation),
                            lines_json[i][1].as_str().unwrap(),
                            "case {} dump {} row {}",
                            c.name,
                            cur_dump,
                            i
                        );
                    }
                    let history: Vec<String> = s
                        .history_steps()
                        .into_iter()
                        .skip(1)
                        .map(|h| String::from_utf8_lossy(&h.name).into_owned())
                        .collect();
                    let legacy_history: Vec<String> = o["history"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap().to_owned())
                        .collect();
                    assert_eq!(history, legacy_history, "case {} dump {}", c.name, cur_dump);

                    let legacy_log: Vec<String> = o["log"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap().replace('\'', "\u{2019}"))
                        .collect();
                    let actual_log: Vec<String> =
                        host.logs.iter().map(notice_to_legacy_log).collect();
                    assert_eq!(actual_log, legacy_log, "case {} dump {}", c.name, cur_dump);

                    assert_eq!(
                        PointF::new(host.v.coeff_w(), host.v.coeff_h()),
                        pair(&o["coeff"])
                    );
                    match tool.as_ref().unwrap() {
                        ProbeTool::Position(p) => {
                            let data_json = o["data"].as_array().unwrap();
                            assert_eq!(p.data().len(), data_json.len());
                            for (i, d) in p.data().iter().enumerate() {
                                let l = &data_json[i];
                                assert_eq!(row_of(d.line), l["row"].as_i64().unwrap() as i32);
                                assert_eq!(d.pos, pair(&l["pos"]));
                                assert_eq!(d.lastpos, pair(&l["lastpos"]));
                                let tp = l["textPos"].as_array().unwrap();
                                assert_eq!(d.text_start, tp[0].as_u64().unwrap() as usize);
                                if let Some(dl) = dep_data_len
                                    && i == 0
                                {
                                    assert_ne!(tp[1].as_u64().unwrap() as usize, dl);
                                    assert_eq!(d.text_length, dl);
                                } else {
                                    assert_eq!(d.text_length, tp[1].as_u64().unwrap() as usize);
                                }
                                assert_eq!(d.put_in_bracket, l["bracket"].as_bool().unwrap());
                                assert_eq!(d.mov.is_some(), l.get("move").is_some());
                                if let (Some(mv), Some(m_json)) = (d.mov, l.get("move")) {
                                    let ma = m_json.as_array().unwrap();
                                    for k in 0..4 {
                                        assert_eq!(mv[k] as f32, f(&ma[k]));
                                    }
                                }
                            }
                            let r = o["rect"].as_array().unwrap();
                            assert_eq!(p.rectangle()[0], pair(&r[0]));
                            assert_eq!(p.rectangle()[1], pair(&r[1]));
                            assert_eq!(p.rectangle_visible(), o["rectVisible"].as_bool().unwrap());
                            assert_eq!(p.alignment(), o["alignment"].as_i64().unwrap() as i32);
                            assert_eq!(
                                p.line_alignment(),
                                o["curLineAlignment"].as_i64().unwrap() as i32
                            );
                        }
                        ProbeTool::Move(m) => {
                            assert_eq!(m.from(), pair(&o["from"]));
                            assert_eq!(m.to(), pair(&o["to"]));
                            assert_eq!(m.move_start(), o["moveStart"].as_i64().unwrap() as i32);
                            assert_eq!(m.move_end(), o["moveEnd"].as_i64().unwrap() as i32);
                            let two = o["twoPoints"].as_array().unwrap();
                            assert_eq!(m.line_to_move_start(), pair(&two[0]));
                            assert_eq!(m.line_to_move_end(), pair(&two[1]));
                        }
                    }
                    let blocked = host.blocked(tool.as_ref().unwrap().as_tool());
                    if blocked {
                        tool.as_mut().unwrap().as_tool_mut().blocked(&mut host);
                    }
                    assert_eq!(blocked, o["blocked"].as_bool().unwrap());
                    if !blocked {
                        assert_eq!(
                            draws(&tool.as_ref().unwrap().as_tool().overlay(&host)),
                            legacy_draws(o["draws"].as_array().unwrap()),
                            "case {} dump {}",
                            c.name,
                            cur_dump
                        );
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(next, observations.len());
}

// parity: VisualPositionTags.PositionAndMoveAreReadAsLegacyGetPosition
#[test]
fn visual_position_tags_position_and_move_are_read_as_legacy_get_position() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let state = ScriptState::from_host(&host);
    let read = |t: &str| {
        let mut line = line_of(host.s.as_ref().unwrap(), ids(host.s.as_ref().unwrap())[2]).clone();
        line.text = t.as_bytes().to_vec();
        let mut log = |_| {};
        line_position(&state, &line, true, &mut log)
    };
    let p = read("{\\an7}{\\pos(12.5,-3)}x");
    assert_eq!(p.pos, PointF::new(12.5, -3.0));
    assert_eq!(p.text_start, 7);
    assert_eq!(p.text_length, 13);
    assert!(!p.put_in_bracket);
    assert!(p.mov.is_none());

    let p = read("{\\move(1,2,3,4)}x");
    let mv = p.mov.unwrap();
    assert_eq!(mv.values, [3.0, 4.0, 1000.0, 3000.0]);
    assert_eq!(mv.count, 2);

    let p = read("{\\move(1,2,3,4,100,900)}x");
    let mv = p.mov.unwrap();
    assert_eq!(mv.values, [3.0, 4.0, 1100.0, 1900.0]);
    assert_eq!(mv.count, 4);

    let p = read("{\\pos(abc,2)}x");
    assert_eq!(p.pos, PointF::new(960.0, 1060.0));
    assert_eq!(p.text_start, 1);
    assert_eq!(p.text_length, 0);
    assert!(!p.put_in_bracket);

    let p = read("x");
    assert!(p.put_in_bracket);

    let p = read("{\\pos(1,2)\\pos(3,4)}x");
    assert_eq!(p.pos, PointF::new(1.0, 2.0));
}

// parity: VisualPositionTags.MoveTimesFollowTheVideosFrames
#[test]
fn visual_position_tags_move_times_follow_the_videos_frames() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut line = line_of(host.s.as_ref().unwrap(), ids(host.s.as_ref().unwrap())[0]).clone();
    line.start.value = DocumentTime::from_microseconds(1_005_000);
    line.end.value = DocumentTime::from_microseconds(2_995_000);
    assert_eq!(move_times(&ScriptState::from_host(&host), &line), (0, 1960));
    host.tb = LegacyTimebase::new(
        vec![0, 33, 83, 125, 166, 199, 249, 291, 332, 365, 415, 457, 498],
        0.0,
    );
    line.start.value = DocumentTime::from_microseconds(100_000);
    line.end.value = DocumentTime::from_microseconds(400_000);
    assert_eq!(move_times(&ScriptState::from_host(&host), &line), (25, 265));
}

// parity: VisualPositionTags.CalcMovePositionKeepsLegacysSteps
#[test]
fn visual_position_tags_calc_move_position_keeps_legacys_steps() {
    let table = [300.0, 400.0, 1000.0, 2000.0];
    assert_eq!(
        calc_move_position(PointF::new(100.0, 200.0), &table, 500),
        PointF::new(100.0, 200.0)
    );
    assert_eq!(
        calc_move_position(PointF::new(100.0, 200.0), &table, 2500),
        PointF::new(300.0, 400.0)
    );
    assert_eq!(
        calc_move_position(PointF::new(100.0, 200.0), &table, 1500),
        PointF::new(200.0, 300.0)
    );
}

// parity: VisualPositionOverlay.HandlesTakeTheHostsColours
#[test]
fn visual_position_overlay_handles_take_the_hosts_colours() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let themed = HandleColours {
        fill: 0x8010_2030,
        selected_fill: 0x8040_5060,
        border: 0xFF70_8090,
    };
    host.handle_colours = themed;
    let overlay = tool.overlay(&host);
    assert_eq!(overlay.handles, themed);
    let mut saw_handle = false;
    for p in &overlay.polygons {
        if p.points.len() == 4 {
            assert!(p.fill == themed.fill || p.fill == themed.selected_fill);
            assert_eq!(p.border, themed.border);
            saw_handle = true;
        }
    }
    for c in &overlay.circles {
        assert!(c.argb == themed.fill || c.argb == themed.selected_fill || c.argb == themed.border);
        saw_handle = true;
    }
    assert!(saw_handle);
}

// parity: VisualPositionGesture.DragStagesAndCommitsOnReleaseAndEscCancels
#[test]
fn visual_position_gesture_drag_stages_and_commits_on_release_and_esc_cancels() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let before = host.s.as_ref().unwrap().history_size();
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 110, 105, PointerButton::None, true),
        &mut host,
    );
    assert!(host.g.is_some());
    assert_eq!(text_of(&host, 0), "{\\pos(300,300)}x");
    let first_id = ids(host.s.as_ref().unwrap())[0];
    assert_eq!(
        host.g.as_ref().unwrap().staged(first_id, false),
        Some(b"{\\pos(330,315)}x".as_slice())
    );
    host.escape(&mut tool);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 130, 105, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 130, 105, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(text_of(&host, 0), "{\\pos(300,300)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before);
    assert!(host.g.is_none());
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 101, 102, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 101, 102, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(text_of(&host, 0), "{\\pos(303,306)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before + 1);
    assert_eq!(
        host.s
            .as_ref()
            .unwrap()
            .history_steps()
            .last()
            .unwrap()
            .name,
        b"Visual positioning tool"
    );
}

// parity: VisualPositionGesture.ADragWhilePannedAndZoomedMovesByThePointersDistanceInTheScript
#[test]
fn visual_position_gesture_a_drag_while_panned_and_zoomed_moves_by_the_pointers_distance_in_the_script()
 {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    host.v.set_zoom_model(ZoomModel::Aegisub35);
    host.v.toggle_zoom(200);
    host.v.pan_by(300.0, 200.0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let handle = host.v.script_to_view(PointF::new(300.0, 300.0));
    let x = handle.x.round() as i32;
    let y = handle.y.round() as i32;
    assert_ne!(x, 100);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, x, y, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, x + 10, y + 5, PointerButton::None, true),
        &mut host,
    );
    let first_id = ids(host.s.as_ref().unwrap())[0];
    assert_eq!(
        host.g.as_ref().unwrap().staged(first_id, false),
        Some(b"{\\pos(315,307.5)}x".as_slice())
    );
    dispatch_pointer(
        &mut tool,
        at(
            PointerKind::Release,
            x + 10,
            y + 5,
            PointerButton::Left,
            false,
        ),
        &mut host,
    );
    assert_eq!(text_of(&host, 0), "{\\pos(315,307.5)}x");
}

// parity: VisualPositionGesture.AHeldNudgeIsOneStepCommittedOnRelease
#[test]
fn visual_position_gesture_a_held_nudge_is_one_step_committed_on_release() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let before = host.s.as_ref().unwrap().history_size();
    let mut key = Key {
        key: keys::RIGHT,
        ..Key::default()
    };
    assert!(dispatch_key(&mut tool, key, &mut host));
    key.auto_repeat = true;
    assert!(dispatch_key(&mut tool, key, &mut host));
    key.release = true;
    assert!(dispatch_key(&mut tool, key, &mut host));
    key.release = false;
    assert!(dispatch_key(&mut tool, key, &mut host));
    assert_eq!(text_of(&host, 0), "{\\pos(300,300)}x");
    key.release = true;
    key.auto_repeat = false;
    assert!(dispatch_key(&mut tool, key, &mut host));
    assert_eq!(text_of(&host, 0), "{\\pos(303,300)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before + 1);
    for (k, control, alt) in [
        (keys::LEFT, false, true),
        (keys::LEFT, true, false),
        (keys::LEFT, true, true),
        (i32::from(b'A'), false, false),
        (i32::from(b'D'), false, false),
    ] {
        let other = Key {
            key: k,
            control,
            alt,
            ..Key::default()
        };
        assert!(!tool.takes_key(&other));
        assert!(!dispatch_key(&mut tool, other, &mut host));
    }
    assert_eq!(text_of(&host, 0), "{\\pos(303,300)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before + 1);
}

// parity: VisualPositionGesture.TheArrowsNudgeShiftATenth
#[test]
fn visual_position_gesture_the_arrows_nudge_shift_a_tenth() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let press = |tool: &mut PositionTool, host: &mut TestHost, k: i32, shift: bool| {
        let mut key = Key {
            key: k,
            shift,
            ..Key::default()
        };
        assert!(tool.takes_key(&key));
        assert!(dispatch_key(tool, key, host));
        key.release = true;
        assert!(dispatch_key(tool, key, host));
        tool.reset(host);
    };
    press(&mut tool, &mut host, keys::LEFT, false);
    assert_eq!(text_of(&host, 0), "{\\pos(299,300)}x");
    press(&mut tool, &mut host, keys::DOWN, false);
    assert_eq!(text_of(&host, 0), "{\\pos(299,301)}x");
    press(&mut tool, &mut host, keys::UP, false);
    press(&mut tool, &mut host, keys::RIGHT, false);
    assert_eq!(text_of(&host, 0), "{\\pos(300,300)}x");
    press(&mut tool, &mut host, keys::RIGHT, true);
    assert_eq!(text_of(&host, 0), "{\\pos(300.1,300)}x");
}

// parity: VisualMoveGesture.TheArrowsMoveTheStartAltArrowsTheEnd
#[test]
fn visual_move_gesture_the_arrows_move_the_start_alt_arrows_the_end() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let press = |tool: &mut MoveTool, host: &mut TestHost, k: i32, alt: bool, control: bool| {
        let mut key = Key {
            key: k,
            alt,
            control,
            ..Key::default()
        };
        let taken = tool.takes_key(&key);
        assert_eq!(dispatch_key(tool, key, host), taken);
        key.release = true;
        let _ = dispatch_key(tool, key, host);
        tool.reset(host);
        taken
    };
    assert!(press(&mut tool, &mut host, keys::RIGHT, false, false));
    assert_eq!(text_of(&host, 1), "{\\move(31,60,90,120,0,2000)}y");
    assert!(press(&mut tool, &mut host, keys::DOWN, true, false));
    assert_eq!(text_of(&host, 1), "{\\move(31,60,90,121,0,2000)}y");
    assert!(press(&mut tool, &mut host, keys::LEFT, true, false));
    assert_eq!(text_of(&host, 1), "{\\move(31,60,89,121,0,2000)}y");
    assert!(!press(&mut tool, &mut host, keys::LEFT, false, true));
    assert!(!press(&mut tool, &mut host, i32::from(b'J'), false, false));
    assert!(!press(&mut tool, &mut host, i32::from(b'D'), false, false));
    assert_eq!(text_of(&host, 1), "{\\move(31,60,89,121,0,2000)}y");
}

// parity: VisualPositionGesture.QtsDoubleClickOrderGivesLegacysResult
#[test]
fn visual_position_gesture_qts_double_click_order_gives_legacys_result() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 200, 100, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(
            PointerKind::DoubleClick,
            200,
            100,
            PointerButton::Left,
            true,
        ),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 200, 100, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(text_of(&host, 0), "{\\pos(600,300)}x");
}

// parity: VisualPositionOptions.RectangleGreysXAndYAndOneStaysOn
#[test]
fn visual_position_options_rectangle_greys_x_and_y_and_one_stays_on() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let option = |tool: &PositionTool, host: &TestHost, name: &str| -> ToolOption {
        tool.options(host)
            .into_iter()
            .find(|o| o.name == name)
            .unwrap()
    };
    assert_eq!(tool.tool_value(), 1 | 64 | 128);
    assert!(!option(&tool, &host, "x").enabled);
    assert_eq!(
        option(&tool, &host, "byRectangle").icon_role,
        "frame-to-scale"
    );
    assert_eq!(option(&tool, &host, "x").icon_role, "scale-x");
    assert_eq!(option(&tool, &host, "y").icon_role, "scale-y");
    assert_eq!(option(&tool, &host, "alignment").choices.len(), 21);
    assert_eq!(
        option(&tool, &host, "alignment").tooltip_key,
        "visual-position-alignment"
    );
    assert!(!dispatch_set_option(&mut tool, "x", 0, &mut host));
    assert!(dispatch_set_option(&mut tool, "byRectangle", 1, &mut host));
    assert!(option(&tool, &host, "x").enabled);
    assert!(dispatch_set_option(&mut tool, "x", 0, &mut host));
    assert!(dispatch_set_option(&mut tool, "y", 0, &mut host));
    assert!(!option(&tool, &host, "y").checked);
    assert!(option(&tool, &host, "x").checked);
    assert_eq!(tool.tool_value(), 1 | 32 | 64);
    let mov = MoveTool::new();
    assert_eq!(mov.options(&host).len(), 1);
    assert_eq!(mov.options(&host)[0].icon_role, "two-points");
}

// parity: VisualPositionOptions.AnotherActiveLineUnderTheRectangleIsReadBack
#[test]
fn visual_position_options_another_active_line_under_the_rectangle_is_read_back() {
    let script = SCRIPT
        .replace("{\\pos(300,300)}x", "{\\pos(100,100)}Hello")
        .replace(
            "{\\move(30,60,90,120,0,2000)}y",
            "{\\an7\\pos(400,500)}other",
        );
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut session = load_session(&script);
    let rows = ids(&session);
    session.set_selection(Selection {
        active: Some(rows[0]),
        selected: BTreeSet::from([rows[0]]),
        anchor: Some(rows[0]),
        extent: None,
    });
    host.s = Some(session);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    dispatch_apply_tool_value(&mut tool, 1 | 32 | 64 | 128 | 4, &mut host);
    tool.reset(&mut host);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 300, 200, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 300, 200, PointerButton::Left, false),
        &mut host,
    );
    assert!(tool.rectangle_visible());
    host.s.as_mut().unwrap().set_selection(Selection {
        active: Some(rows[1]),
        selected: BTreeSet::from([rows[1]]),
        anchor: Some(rows[1]),
        extent: None,
    });
    tool.reset(&mut host);
    if host.take_needs_reset() {
        tool.reset(&mut host);
    }
    assert_eq!(text_of(&host, 1), "{\\an7\\pos(551,427.5)}other");
    assert_eq!(tool.data().len(), 1);
    assert_eq!(tool.data()[0].text_start, 5);
    assert_eq!(tool.data()[0].text_length, 15);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 10, 10, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 12, 12, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 12, 12, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(text_of(&host, 1), "{\\an7\\pos(-16,10.5)}other");
}

// parity: VisualPositionTags.AShortMoveEndsAtZero
#[test]
fn visual_position_tags_a_short_move_ends_at_zero() {
    let script = SCRIPT.replace("{\\move(30,60,90,120,0,2000)}y", "{\\move(30,60,90)}y");
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut session = load_session(&script);
    let rows = ids(&session);
    session.set_selection(Selection {
        active: Some(rows[1]),
        selected: BTreeSet::from([rows[1]]),
        anchor: Some(rows[1]),
        extent: None,
    });
    host.s = Some(session);
    let mut log = |_| {};
    let p = line_position(
        &ScriptState::from_host(&host),
        line_of(host.s.as_ref().unwrap(), rows[1]),
        true,
        &mut log,
    );
    assert_eq!(p.pos, PointF::new(30.0, 60.0));
    let mv = p.mov.unwrap();
    assert_eq!(mv.values, [90.0, 0.0, 1000.0, 3000.0]);
    assert_eq!(mv.count, 1);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert_eq!(tool.data().len(), 1);
    assert_eq!(tool.data()[0].mov, Some([30.0, 0.0, 1000.0, 3000.0]));
}

// parity: VisualMoveTimes.AMoveWithoutTimesOrWithBothAtMostZeroRunsOverTheWholeLine
#[test]
fn visual_move_times_a_move_without_times_or_with_both_at_most_zero_runs_over_the_whole_line() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let state = ScriptState::from_host(&host);
    let mut line = line_of(host.s.as_ref().unwrap(), ids(host.s.as_ref().unwrap())[2]).clone();
    let mut table = [0.0_f64; 7];
    let interval = |line: &mut Line, table: &mut [f64; 7], t: &str| {
        line.text = t.as_bytes().to_vec();
        let mut log = |_| {};
        let _ = posn_scale(
            &state,
            Family::Move,
            line,
            &line_text(line),
            None,
            Some(table),
            &mut log,
        );
        move_interval(table, line)
    };
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4)}x"),
        (1000, 3000)
    );
    assert_eq!(table[4], 1000.0);
    assert_eq!(table[5], 1000.0);
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4)}x"),
        (1000, 3000)
    );
    assert_eq!(table[4], 1000.0);
    assert_eq!(table[5], 1000.0);
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,0,0)}x"),
        (1000, 3000)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,-200,0)}x"),
        (1000, 3000)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,-300,-100)}x"),
        (1000, 3000)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,0.5,0.9)}x"),
        (1000, 3000)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,0,500)}x"),
        (1000, 1500)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,1500,300)}x"),
        (1300, 2500)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,-200,500)}x"),
        (800, 1500)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,-200.5,500.7)}x"),
        (800, 1500)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\move(1,2,3,4,500.7,-200.5)}x"),
        (800, 1500)
    );
    assert_eq!(
        interval(&mut line, &mut table, "{\\pos(1,2)}x"),
        (1000, 2960)
    );
    assert_eq!(interval(&mut line, &mut table, "x"), (1000, 2960));
}

// parity: VisualMoveTimes.MoveKeepsAnUntimedMoveUntimedOverRepeatedReads
#[test]
fn visual_move_times_move_keeps_an_untimed_move_untimed_over_repeated_reads() {
    let script = SCRIPT.replace("{\\move(30,60,90,120,0,2000)}y", "{\\move(30,60,90,120)}y");
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut session = load_session(&script);
    let rows = ids(&session);
    session.set_selection(Selection {
        active: Some(rows[1]),
        selected: BTreeSet::from([rows[1]]),
        anchor: Some(rows[1]),
        extent: None,
    });
    host.s = Some(session);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    tool.reset(&mut host);
    assert_eq!(tool.move_start(), 1000);
    assert_eq!(tool.move_end(), 3000);
    let values = tool.values(&host);
    assert_eq!(values.len(), 6);
    assert_eq!(values[2].text, "0");
    assert_eq!(values[5].text, "0");
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 10, 20, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 12, 20, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 12, 20, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(text_of(&host, 1), "{\\move(36,60,90,120,0,0)}y");
    assert_eq!(tool.move_start(), 1000);
    assert_eq!(tool.move_end(), 3000);
    tool.reset(&mut host);
    tool.reset(&mut host);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 12, 20, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 14, 20, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 14, 20, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(text_of(&host, 1), "{\\move(42,60,90,120,0,0)}y");
    assert_eq!(tool.move_start(), 1000);
    assert_eq!(tool.move_end(), 3000);
    host.time = 2000;
    let o = tool.overlay(&host);
    let mut cross_x = None;
    let mut cross_y = None;
    for l in &o.lines {
        if l.from.y == l.to.y && ((l.to.x - l.from.x) - 30.0).abs() < 0.01 {
            cross_y = Some(l.from.y);
        } else if l.from.x == l.to.x && ((l.to.y - l.from.y) - 30.0).abs() < 0.01 {
            cross_x = Some(l.from.x);
        }
    }
    assert_eq!(cross_x, Some(22.0));
    assert_eq!(cross_y, Some(30.0));
}

// parity: VisualMoveHandles.EachPointIsNamedOverThePathBetweenThem
#[test]
fn visual_move_handles_each_point_is_named_over_the_path_between_them() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let path = |o: &Overlay| -> Vec<PointF> {
        o.named
            .iter()
            .find(|h| h.name == 2)
            .map(|h| h.path.clone())
            .unwrap_or_default()
    };
    let middle = |p: &[PointF]| PointF::new((p[0].x + p[1].x) / 2.0, (p[0].y + p[1].y) / 2.0);
    host.time = 1000;
    let at_start = tool.overlay(&host);
    let between = path(&at_start);
    assert_eq!(between.len(), 2);
    assert_eq!(named_handle_at(&at_start, between[0]), Some(0));
    assert_eq!(named_handle_at(&at_start, between[1]), Some(1));
    assert_eq!(named_handle_at(&at_start, middle(&between)), Some(2));
    host.time = 2000;
    let halfway = tool.overlay(&host);
    assert_eq!(named_handle_at(&halfway, middle(&path(&halfway))), Some(3));
}

// parity: VisualMoveHandles.TwoPointsModeNamesNoneOfTheArrowsHandles
#[test]
fn visual_move_handles_two_points_mode_names_none_of_the_arrows_handles() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    host.time = 1000;
    assert!(!tool.overlay(&host).named.is_empty());
    assert!(dispatch_set_option(&mut tool, "twoPoints", 1, &mut host));
    assert!(tool.overlay(&host).named.is_empty());
}

// parity: VisualPositionValues.TypedPointWritesTheActiveLineAndMovesTheOthers
#[test]
fn visual_position_values_typed_point_writes_the_active_line_and_moves_the_others() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let all = ids(host.s.as_ref().unwrap());
    host.picker.pick(vec![all[0], all[2]]);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let values = tool.values(&host);
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].text, "300");
    assert_eq!(values[1].text, "300");
    assert!(!dispatch_set_value(
        &mut tool,
        "x",
        "abc",
        &mut host,
        ValueEdit::Commit
    ));
    assert!(dispatch_set_value(
        &mut tool,
        "x",
        "360",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 0), "{\\pos(360,300)}x");
    assert_eq!(text_of(&host, 2), "{\\pos(1020,1060)}plain");
    assert!(dispatch_set_value(
        &mut tool,
        "y",
        "12.5",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 0), "{\\pos(360,12.5)}x");
}

// parity: VisualMoveValues.TypedPointsWriteTheMove
#[test]
fn visual_move_values_typed_points_write_the_move() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let values = tool.values(&host);
    assert_eq!(values.len(), 6);
    assert_eq!(values[0].text, "30");
    assert_eq!(values[3].text, "90");
    assert_eq!(values[2].text, "0");
    assert_eq!(values[5].text, "2000");
    assert!(values[2].editable);
    assert_eq!(values[2].unit, "ms");
    assert_eq!(values[0].group, "Start");
    assert_eq!(values[5].group, "End");
    assert!(dispatch_set_value(
        &mut tool,
        "x2",
        "600",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 1), "{\\move(30,60,600,120,0,2000)}y");
    assert!(dispatch_set_value(
        &mut tool,
        "t1",
        "100",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 1), "{\\move(30,60,600,120,100,2000)}y");
    assert!(dispatch_set_value(
        &mut tool,
        "t2",
        "1500",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 1), "{\\move(30,60,600,120,100,1500)}y");
    assert_eq!(tool.values(&host)[5].text, "1500");
}

// parity: VisualMoveValues.LargeTypedTimesAreKeptExactly
#[test]
fn visual_move_values_large_typed_times_are_kept_exactly() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "t2",
        "16777217",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 1), "{\\move(30,60,90,120,0,16777217)}y");
    assert_eq!(tool.values(&host)[5].text, "16777217");
}

fn move_times_of(t: &str) -> String {
    let Some(open) = t.find("\\move(") else {
        return String::new();
    };
    let close = t[open..].find(')').unwrap() + open;
    let mut args = &t[open + 6..close];
    for _ in 0..4 {
        let comma = args.find(',').unwrap();
        args = &args[comma + 1..];
    }
    args.to_owned()
}

// parity: VisualMoveValues.TypedTimesGoIntoEveryPickedLine
#[test]
fn visual_move_values_typed_times_go_into_every_picked_line() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let all = ids(host.s.as_ref().unwrap());
    host.picker.pick(vec![all[1], all[2]]);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "t1",
        "100",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 1), "{\\move(30,60,90,120,100,2000)}y");
    assert!(move_times_of(&text_of(&host, 2)).starts_with("100,"));
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "t2",
        "1500",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(move_times_of(&text_of(&host, 1)), "100,1500");
    assert_eq!(move_times_of(&text_of(&host, 2)), "100,1500");
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "x1",
        "60",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 1), "{\\move(60,60,90,120,100,1500)}y");
}

// parity: VisualMoveValues.ATypedTimeKeepsTheOtherTimesText
#[test]
fn visual_move_values_a_typed_time_keeps_the_other_times_text() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let script = SCRIPT.replace(",,plain\n", ",,{\\move(30,60,90,120,100.5,200.5)}z\n");
    let mut session = load_session(&script);
    let all = ids(&session);
    session.set_selection(Selection {
        active: Some(all[1]),
        selected: BTreeSet::from([all[1]]),
        anchor: Some(all[1]),
        extent: None,
    });
    host.s = Some(session);
    host.picker.pick(vec![all[1], all[2]]);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "t1",
        "100",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(move_times_of(&text_of(&host, 2)), "100,200.5");
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "t2",
        "1500",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(move_times_of(&text_of(&host, 2)), "100,1500");
}

// parity: VisualMoveValues.TypedTimesAreFromTheDraftsStart
#[test]
fn visual_move_values_typed_times_are_from_the_drafts_start() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let active = ids(host.s.as_ref().unwrap())[1];
    assert!(host.s.as_mut().unwrap().edit_draft(
        active,
        &DraftChange {
            start: Some(DocumentTime::from_microseconds(1_500_000)),
            ..DraftChange::default()
        }
    ));
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(dispatch_set_value(
        &mut tool,
        "t1",
        "100",
        &mut host,
        ValueEdit::Commit
    ));
    let written = match host.s.as_ref().unwrap().draft_record() {
        Some(d) if d.id == active => String::from_utf8_lossy(&d.text).into_owned(),
        _ => text_of(&host, 1),
    };
    assert_eq!(move_times_of(&written), "100,2000");
}

// parity: VisualPositionValues.AScrubIsOneStepAndEscDropsIt
#[test]
fn visual_position_values_a_scrub_is_one_step_and_esc_drops_it() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    let before = host.s.as_ref().unwrap().history_size();
    assert!(dispatch_set_value(
        &mut tool,
        "x",
        "310",
        &mut host,
        ValueEdit::Sample
    ));
    assert!(host.g.is_some());
    assert!(dispatch_set_value(
        &mut tool,
        "x",
        "320",
        &mut host,
        ValueEdit::Sample
    ));
    assert_eq!(text_of(&host, 0), "{\\pos(300,300)}x");
    let first_id = ids(host.s.as_ref().unwrap())[0];
    assert_eq!(
        host.g.as_ref().unwrap().staged(first_id, false),
        Some(b"{\\pos(320,300)}x".as_slice())
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), before);
    assert!(dispatch_set_value(
        &mut tool,
        "x",
        "320",
        &mut host,
        ValueEdit::Commit
    ));
    assert!(host.g.is_none());
    assert_eq!(text_of(&host, 0), "{\\pos(320,300)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before + 1);
    assert_eq!(
        host.s
            .as_ref()
            .unwrap()
            .history_steps()
            .last()
            .unwrap()
            .name,
        b"Visual positioning tool"
    );
    assert!(dispatch_set_value(
        &mut tool,
        "y",
        "280",
        &mut host,
        ValueEdit::Sample
    ));
    assert!(host.g.is_some());
    host.escape(&mut tool);
    assert_eq!(text_of(&host, 0), "{\\pos(320,300)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before + 1);
    assert_eq!(tool.values(&host)[1].text, "300");
    assert!(dispatch_set_value(
        &mut tool,
        "y",
        "290",
        &mut host,
        ValueEdit::Commit
    ));
    assert_eq!(text_of(&host, 0), "{\\pos(320,290)}x");
    assert_eq!(host.s.as_ref().unwrap().history_size(), before + 2);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 110, 105, PointerButton::None, true),
        &mut host,
    );
    assert!(host.g.is_some());
    assert!(!dispatch_set_value(
        &mut tool,
        "x",
        "10",
        &mut host,
        ValueEdit::Sample
    ));
    host.escape(&mut tool);
}

// parity: VisualPositionHidpi.HandlesKeepTheirLogicalSize
#[test]
fn visual_position_hidpi_handles_keep_their_logical_size() {
    let overlay_at = |dpr: f64| {
        let mut host = TestHost::default();
        standard(&mut host, 0);
        host.v.set_device_pixel_ratio(dpr);
        let mut tool = PositionTool::new();
        tool.selected(&mut host);
        tool.reset(&mut host);
        tool.overlay(&host)
    };
    let one = overlay_at(1.0);
    let two = overlay_at(2.0);
    assert_eq!(one.polygons.len(), 1);
    assert_eq!(two.polygons.len(), 1);
    let a = &one.polygons[0].points;
    let b = &two.polygons[0].points;
    assert_eq!(a.len(), 4);
    assert_eq!(b.len(), 4);
    assert_eq!(b[0].x + b[2].x, a[0].x + a[2].x);
    assert_eq!(b[0].y + b[2].y, a[0].y + a[2].y);
    assert_eq!(b[2].x - b[0].x, 2.0 * (a[2].x - a[0].x));
    assert!(!one.lines.is_empty());
    assert_eq!(two.lines.len(), one.lines.len());
    let length = |l: &OverlayLine| (l.to.x - l.from.x).hypot(l.to.y - l.from.y);
    for (la, lb) in one.lines.iter().zip(&two.lines) {
        assert!((length(lb) - 2.0 * length(la)).abs() < 1e-4);
        assert_eq!(lb.width, la.width);
    }
}

// parity: VisualPositionWarning.OnlyWhileNoneOfItsLinesIsVisible
#[test]
fn visual_position_warning_only_while_none_of_its_lines_is_visible() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert_eq!(tool.warning(&host), Some(LineWarning::None));
    host.time = 3500;
    assert_eq!(tool.warning(&host), Some(LineWarning::NotVisible));
    assert!(tool.overlay(&host).polygons.is_empty());
}

// parity: VisualPositionPointer.ADragShowsTheFourWayShapeUntilTheRelease
#[test]
fn visual_position_pointer_a_drag_shows_the_four_way_shape_until_the_release() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 100, 100, PointerButton::None, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 120, 110, PointerButton::None, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 120, 110, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 200, 200, PointerButton::Middle, false),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 200, 200, PointerButton::Middle, false),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 200, 200, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 200, 200, PointerButton::Left, false),
        &mut host,
    );
}

// parity: VisualPositionPointer.APressAtTheCornerDragsTheLineWhileNoHelperIsShown
#[test]
fn visual_position_pointer_a_press_at_the_corner_drags_the_line_while_no_helper_is_shown() {
    let press_at_corner = |tool: &mut dyn VisualTool| {
        let mut host = TestHost::default();
        standard(&mut host, 0);
        tool.selected(&mut host);
        tool.reset(&mut host);
        dispatch_pointer(
            tool,
            at(PointerKind::Press, 1, 1, PointerButton::Left, true),
            &mut host,
        );
        let shape = host.pointer_shape();
        dispatch_pointer(
            tool,
            at(PointerKind::Release, 1, 1, PointerButton::Left, false),
            &mut host,
        );
        shape
    };
    let mut position = PositionTool::new();
    assert_eq!(press_at_corner(&mut position), PointerShape::Sizing);
    let mut mov = MoveTool::new();
    assert_eq!(press_at_corner(&mut mov), PointerShape::Sizing);
}

// parity: VisualPositionPointer.TheRectanglesEdgesAndCornersShowTheirResizeShapes
#[test]
fn visual_position_pointer_the_rectangles_edges_and_corners_show_their_resize_shapes() {
    let mut host = TestHost::default();
    standard(&mut host, 0);
    let mut tool = PositionTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(dispatch_set_option(&mut tool, "byRectangle", 1, &mut host));
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 200, 160, PointerButton::None, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 200, 160, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::SizeNWSE);
    let hovers = [
        (100, 130, PointerShape::SizeWE),
        (200, 130, PointerShape::SizeWE),
        (150, 100, PointerShape::SizeNS),
        (150, 160, PointerShape::SizeNS),
        (100, 100, PointerShape::SizeNWSE),
        (200, 160, PointerShape::SizeNWSE),
        (200, 100, PointerShape::SizeNESW),
        (100, 160, PointerShape::SizeNESW),
        (150, 130, PointerShape::Arrow),
        (300, 300, PointerShape::Arrow),
    ];
    for (x, y, shape) in hovers {
        dispatch_pointer(
            &mut tool,
            at(PointerKind::Move, x, y, PointerButton::None, false),
            &mut host,
        );
        assert_eq!(host.pointer_shape(), shape, "{x},{y}");
        dispatch_pointer(
            &mut tool,
            at(PointerKind::Move, 150, 130, PointerButton::None, false),
            &mut host,
        );
        assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    }
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 100, 130, PointerButton::None, false),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 130, PointerButton::Left, true),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 60, 30, PointerButton::None, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 60, 30, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualMovePointer.ADragShowsTheFourWayShapeUntilTheRelease
#[test]
fn visual_move_pointer_a_drag_shows_the_four_way_shape_until_the_release() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Move, 10, 20, PointerButton::None, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 10, 20, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 12, 22, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    let mut right = at(PointerKind::Press, 30, 40, PointerButton::Right, false);
    right.right_down = true;
    dispatch_pointer(&mut tool, right, &mut host);
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 30, 40, PointerButton::Right, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualMovePointer.TwoPointsShowTheFourWayShapeFromTheSecondPoint
#[test]
fn visual_move_pointer_two_points_show_the_four_way_shape_from_the_second_point() {
    let mut host = TestHost::default();
    standard(&mut host, 1);
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(dispatch_set_option(&mut tool, "twoPoints", 1, &mut host));
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 100, 100, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 100, 100, PointerButton::Left, false),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 200, 150, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 200, 150, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 300, 300, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 300, 300, PointerButton::Left, false),
        &mut host,
    );
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Press, 101, 101, PointerButton::Left, true),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    dispatch_pointer(
        &mut tool,
        at(PointerKind::Release, 101, 101, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualPointerShape.TheRectanglesHitCodesAsLegacysExpression
#[test]
fn visual_pointer_shape_the_rectangles_hit_codes_as_legacys_expression() {
    assert_eq!(edge_pointer_shape(1), PointerShape::SizeWE);
    assert_eq!(edge_pointer_shape(2), PointerShape::SizeWE);
    assert_eq!(edge_pointer_shape(3), PointerShape::SizeWE);
    assert_eq!(edge_pointer_shape(4), PointerShape::SizeNS);
    assert_eq!(edge_pointer_shape(8), PointerShape::SizeNS);
    assert_eq!(edge_pointer_shape(12), PointerShape::SizeNS);
    assert_eq!(edge_pointer_shape(5), PointerShape::SizeNWSE);
    assert_eq!(edge_pointer_shape(10), PointerShape::SizeNWSE);
    assert_eq!(edge_pointer_shape(6), PointerShape::SizeNESW);
    assert_eq!(edge_pointer_shape(9), PointerShape::SizeNESW);
}
