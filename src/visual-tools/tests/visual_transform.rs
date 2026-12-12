use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use hikari_ass::load_ass;
use hikari_document::{Command, CommandRefusal, DocumentSession, DraftChange, Selection};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId, SharedLine};
use hikari_visual_tools::{
    Family, Gesture, HandleColours, IntRect, Key, LegacyTimebase, Overlay, PointF, Pointer,
    PointerButton, PointerKind, PointerShape, RotationXYTool, RotationZTool, ScaleTool,
    SourceGeometry, ToolNotice, ToolValue, ValueEdit, VideoView, VisualHost, VisualTool,
    XYProjection, draw_xy_grid, family_info, keys, named_handle_at, project_xy, transform,
};
use serde_json::Value;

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

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let fs = style.font_size;
        let sx = style.scale_x / 100.0;
        let sy = style.scale_y / 100.0;
        let len = text.encode_utf16().count();
        Some(TextExtents {
            width: f64::from(((len as f64) * fs * 0.5 * sx) as f32),
            height: f64::from((fs * sy) as f32),
            descent: f64::from((fs * 0.2 * sy) as f32),
            ext_lead: f64::from((fs * 0.1 * sy) as f32),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MeasureKey {
    text: String,
    fontname: String,
    fontsize: u64,
    bold: bool,
    italic: bool,
    scale_x: u64,
    scale_y: u64,
    spacing: u64,
}

fn norm_f64(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

impl MeasureKey {
    fn from_style(style: &TextMeasureStyle, text: &str) -> Self {
        Self {
            text: text.to_owned(),
            fontname: style.font_family.clone(),
            fontsize: norm_f64(style.font_size),
            bold: style.bold,
            italic: style.italic,
            scale_x: norm_f64(style.scale_x),
            scale_y: norm_f64(style.scale_y),
            spacing: norm_f64(style.spacing),
        }
    }

    fn from_json(e: &Value) -> Self {
        let fstr = |name: &str| {
            e[name]
                .as_str()
                .unwrap_or("0")
                .parse::<f64>()
                .unwrap_or(0.0)
        };
        Self {
            text: e["text"].as_str().unwrap_or("").to_owned(),
            fontname: e["fontname"].as_str().unwrap_or("").to_owned(),
            fontsize: norm_f64(fstr("fontsize")),
            bold: e["bold"].as_bool().unwrap_or(false),
            italic: e["italic"].as_bool().unwrap_or(false),
            scale_x: norm_f64(fstr("scaleX")),
            scale_y: norm_f64(fstr("scaleY")),
            spacing: norm_f64(fstr("spacing")),
        }
    }
}

#[derive(Default)]
struct CapturedMeasure {
    answers: BTreeMap<MeasureKey, TextExtents>,
    calls: Mutex<Vec<MeasureKey>>,
}

impl TextMeasurePort for CapturedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let k = MeasureKey::from_style(style, text);
        self.calls.lock().unwrap().push(k.clone());
        let Some(ext) = self.answers.get(&k) else {
            panic!("legacy never measured {k:?}");
        };
        Some(*ext)
    }
}

struct TestHost<'a> {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    targets: Vec<LineId>,
    time: i64,
    base: LegacyTimebase,
    fixed_measure: FixedMeasure,
    measure_port: Option<&'a dyn TextMeasurePort>,
    caret: (usize, usize),
    logged: Vec<ToolNotice>,
    history: Vec<String>,
    sent: Vec<String>,
    refuse: Option<CommandRefusal>,
    needs_reset: bool,
    pointer_shape: PointerShape,
    handle_colours: HandleColours,
}

impl Default for TestHost<'_> {
    fn default() -> Self {
        Self {
            v: VideoView::default(),
            s: None,
            g: None,
            targets: Vec::new(),
            time: 0,
            base: LegacyTimebase::default(),
            fixed_measure: FixedMeasure,
            measure_port: None,
            caret: (0, 0),
            logged: Vec::new(),
            history: Vec::new(),
            sent: Vec::new(),
            refuse: None,
            needs_reset: false,
            pointer_shape: PointerShape::Arrow,
            handle_colours: HandleColours::default(),
        }
    }
}

impl VisualHost for TestHost<'_> {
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
        self.targets.clone()
    }

    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        let Some(session) = self.s.as_ref() else {
            return Err(CommandRefusal::Invalid);
        };
        if self.g.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let g = Gesture::begin(session, targets, history)?;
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
        let name = String::from_utf8_lossy(g.history()).into_owned();
        let action = if name == family_info(Family::Scale).history {
            "40".to_owned()
        } else if name == family_info(Family::RotationZ).history {
            "41".to_owned()
        } else if name == family_info(Family::RotationXY).history {
            "42".to_owned()
        } else {
            name
        };
        let active = self.active_line();
        let several = !(g.targets().len() == 1 && active == Some(g.targets()[0]));
        if let Some(r) = self.refuse.take() {
            return Err(r);
        }
        let session = self.s.as_mut().ok_or(CommandRefusal::Invalid)?;
        let steps = session.history_size();
        let res = g.commit(session);
        if session.history_size() > steps {
            if several {
                self.history.push(format!("dummy {action}"));
            } else {
                self.sent.push(action);
            }
            self.needs_reset = true;
        }
        res
    }

    fn cancel_gesture(&mut self) {
        self.g = None;
    }

    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.encode_utf16().count() as i32, 14)
    }

    fn tool_changed(&mut self) {}

    fn video_time_ms(&self) -> i64 {
        self.time
    }

    fn timebase(&self) -> LegacyTimebase {
        self.base.clone()
    }

    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        Some(self.measure_port.unwrap_or(&self.fixed_measure))
    }

    fn editor_selection(&self) -> (usize, usize) {
        self.caret
    }

    fn set_editor_selection(&mut self, from: usize, to: usize) {
        self.caret = (from, to);
    }

    fn log(&mut self, notice: ToolNotice) {
        self.logged.push(notice);
    }

    fn handle_colours(&self) -> HandleColours {
        self.handle_colours
    }

    fn pointer_shape(&self) -> PointerShape {
        self.pointer_shape
    }

    fn set_pointer_shape(&mut self, shape: PointerShape) {
        self.pointer_shape = shape;
    }
}

fn ass_time(ms: i32) -> String {
    let cs = ms / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        (cs / 6000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

#[derive(Clone, Default)]
struct CaseStyle {
    name: String,
    fontname: String,
    fontsize: String,
    scale_x: String,
    scale_y: String,
    spacing: String,
    angle: String,
    outline: String,
    shadow: String,
    alignment: String,
    margin_l: String,
    margin_r: String,
    margin_v: String,
    bold: bool,
    italic: bool,
}

impl CaseStyle {
    fn line(&self) -> String {
        format!(
            "Style: {},{},{},&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,{},{},0,0,{},{},{},{},0,{},{},{},{},{},{},1",
            self.name,
            self.fontname,
            self.fontsize,
            if self.bold { "-1" } else { "0" },
            if self.italic { "-1" } else { "0" },
            self.scale_x,
            self.scale_y,
            self.spacing,
            self.angle,
            self.outline,
            self.shadow,
            self.alignment,
            self.margin_l,
            self.margin_r,
            self.margin_v
        )
    }
}

#[derive(Clone, Default)]
struct Case {
    name: String,
    client_w: i32,
    client_h: i32,
    panel: i32,
    frame: SourceGeometry,
    view_zoom: Vec<String>,
    rect: IntRect,
    zoom_move: PointF,
    zoom_scale: PointF,
    script_w: i32,
    script_h: i32,
    time: i64,
    fps: f64,
    tl: bool,
    styles: Vec<CaseStyle>,
    lines: Vec<String>,
    translations: Vec<String>,
    active: usize,
    select: Vec<usize>,
    caret_from: usize,
    caret_to: usize,
    ops: Vec<String>,
}

fn read_cases_from(rel_path: &str) -> Vec<Case> {
    let raw = fs::read_to_string(repo_root().join(rel_path)).unwrap();
    let mut out = Vec::new();
    let mut c = Case {
        zoom_scale: PointF::new(1.0, 1.0),
        ..Case::default()
    };
    let mut in_ops = false;
    for text in raw.lines() {
        let mut tokens = text.split_whitespace();
        let Some(key) = tokens.next() else {
            continue;
        };
        if key.starts_with('#') {
            continue;
        }
        if key == "case" {
            c = Case {
                name: tokens.next().unwrap_or("").to_owned(),
                zoom_scale: PointF::new(1.0, 1.0),
                ..Case::default()
            };
            in_ops = false;
        } else if key == "end" {
            out.push(c.clone());
        } else if key == "tool" || in_ops {
            in_ops = true;
            c.ops.push(text.to_owned());
        } else if key == "client" {
            c.client_w = tokens.next().unwrap().parse().unwrap();
            c.client_h = tokens.next().unwrap().parse().unwrap();
            c.panel = tokens.next().unwrap().parse().unwrap();
        } else if key == "frame" {
            c.frame.width = tokens.next().unwrap().parse().unwrap();
            c.frame.height = tokens.next().unwrap().parse().unwrap();
            c.frame.sar_num = tokens.next().unwrap().parse().unwrap();
            c.frame.sar_den = tokens.next().unwrap().parse().unwrap();
        } else if key == "viewzoom" {
            c.view_zoom.push(text.to_owned());
        } else if key == "rect" {
            c.rect.left = tokens.next().unwrap().parse().unwrap();
            c.rect.top = tokens.next().unwrap().parse().unwrap();
            c.rect.right = tokens.next().unwrap().parse().unwrap();
            c.rect.bottom = tokens.next().unwrap().parse().unwrap();
        } else if key == "zoom" {
            c.zoom_move.x = tokens.next().unwrap().parse().unwrap();
            c.zoom_move.y = tokens.next().unwrap().parse().unwrap();
            c.zoom_scale.x = tokens.next().unwrap().parse().unwrap();
            c.zoom_scale.y = tokens.next().unwrap().parse().unwrap();
        } else if key == "script" {
            c.script_w = tokens.next().unwrap().parse().unwrap();
            c.script_h = tokens.next().unwrap().parse().unwrap();
        } else if key == "time" {
            c.time = tokens.next().unwrap().parse().unwrap();
        } else if key == "fps" {
            c.fps = tokens.next().unwrap().parse().unwrap();
        } else if key == "tlmode" {
            c.tl = true;
        } else if key == "style" {
            c.styles.push(CaseStyle {
                name: tokens.next().unwrap().to_owned(),
                fontname: "Garamond".to_owned(),
                fontsize: tokens.next().unwrap().to_owned(),
                scale_x: tokens.next().unwrap().to_owned(),
                scale_y: tokens.next().unwrap().to_owned(),
                spacing: "0".to_owned(),
                angle: tokens.next().unwrap().to_owned(),
                outline: tokens.next().unwrap().to_owned(),
                shadow: tokens.next().unwrap().to_owned(),
                alignment: tokens.next().unwrap().to_owned(),
                margin_l: tokens.next().unwrap().to_owned(),
                margin_r: tokens.next().unwrap().to_owned(),
                margin_v: tokens.next().unwrap().to_owned(),
                bold: false,
                italic: false,
            });
        } else if key == "stylefont" {
            let bold: i32 = tokens.next().unwrap().parse().unwrap();
            let italic: i32 = tokens.next().unwrap().parse().unwrap();
            let spacing = tokens.next().unwrap().to_owned();
            let mut parts = text.splitn(5, char::is_whitespace);
            let _ = parts.next();
            let _ = parts.next();
            let _ = parts.next();
            let _ = parts.next();
            let fontname = parts.next().unwrap_or("").trim().to_owned();
            let st = c.styles.last_mut().unwrap();
            st.bold = bold != 0;
            st.italic = italic != 0;
            st.spacing = spacing;
            st.fontname = fontname;
        } else if key == "line" {
            let bar = text.find('|').unwrap();
            let mut hdr = text[..bar].split_whitespace();
            let _ = hdr.next();
            let start: i32 = hdr.next().unwrap().parse().unwrap();
            let end: i32 = hdr.next().unwrap().parse().unwrap();
            let style = hdr.next().unwrap().to_owned();
            let ml: i32 = hdr.next().unwrap().parse().unwrap();
            let mr: i32 = hdr.next().unwrap().parse().unwrap();
            let mv: i32 = hdr.next().unwrap().parse().unwrap();
            let comment: i32 = hdr.next().unwrap().parse().unwrap();
            let after_bar = &text[bar + 1..];
            let (body, tl_text) = match after_bar.find('|') {
                Some(bar2) => (&after_bar[..bar2], &after_bar[bar2 + 1..]),
                None => (after_bar, ""),
            };
            c.translations.push(tl_text.to_owned());
            c.lines.push(format!(
                "{}0,{},{},{},,{},{},{},,{body}",
                if comment != 0 {
                    "Comment: "
                } else {
                    "Dialogue: "
                },
                ass_time(start),
                ass_time(end),
                style,
                ml,
                mr,
                mv
            ));
        } else if key == "active" {
            c.active = tokens.next().unwrap().parse().unwrap();
        } else if key == "select" {
            for t in tokens {
                c.select.push(t.parse().unwrap());
            }
        } else if key == "caret" {
            c.caret_from = tokens.next().unwrap().parse().unwrap();
            c.caret_to = tokens.next().unwrap().parse().unwrap();
        }
    }
    out
}

fn read_cases() -> Vec<Case> {
    read_cases_from("tests/fixtures/legacy-cases/inputs/visual-t3-cases.txt")
}

fn case_named(name: &str) -> Case {
    read_cases()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no case {name}"))
}

fn read_observations(rel_path: &str) -> BTreeMap<String, Vec<Value>> {
    let raw = fs::read_to_string(repo_root().join(rel_path)).unwrap();
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(trimmed).unwrap();
        let name = v["case"].as_str().unwrap().to_owned();
        out.entry(name).or_default().push(v);
    }
    out
}

fn json_f32(v: &Value) -> f32 {
    if let Some(s) = v.as_str() {
        s.parse::<f32>().unwrap()
    } else {
        v.as_f64().unwrap() as f32
    }
}

fn json_pair(v: &Value) -> PointF {
    let a = v.as_array().unwrap();
    PointF::new(json_f32(&a[0]), json_f32(&a[1]))
}

fn set_up(host: &mut TestHost<'_>, c: &Case) {
    host.v.set_client(c.client_w, c.client_h, c.panel);
    host.v.set_script(c.script_w, c.script_h);
    host.v.open(c.frame);
    for op in &c.view_zoom {
        let mut tokens = op.split_whitespace();
        let _kind = tokens.next();
        let percent: f32 = tokens.next().unwrap().parse().unwrap();
        let x: i32 = tokens.next().unwrap().parse().unwrap();
        let y: i32 = tokens.next().unwrap().parse().unwrap();
        host.v.zoom_at(percent, x, y);
        host.v.refresh_tool_transform();
    }
    let mut script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {}\nPlayResY: {}\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        c.script_w, c.script_h
    );
    for s in &c.styles {
        script.push_str(&s.line());
        script.push('\n');
    }
    script.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for l in &c.lines {
        script.push_str(l);
        script.push('\n');
    }
    let mut session = load_session(&script);
    let all = ids(&session);
    assert_eq!(all.len(), c.lines.len());
    let rev = session.revision();
    let tl = c.tl;
    let translations = c.translations.clone();
    let touches: BTreeSet<LineId> = all.iter().copied().collect();
    let all_clone = all.clone();
    assert!(
        session
            .run(Command::new("set up", rev, touches, false, move |d| {
                if tl {
                    d.set_script_info(b"TLMode", b"Yes".to_vec());
                }
                for (i, id) in all_clone.iter().enumerate() {
                    let Some(existing) = d.line(*id) else {
                        return false;
                    };
                    let mut updated = (**existing).clone();
                    updated.translation = translations[i].as_bytes().to_vec();
                    if !d.replace_line(SharedLine::new(updated)) {
                        return false;
                    }
                }
                true
            }))
            .is_ok()
    );
    let active = all[c.active];
    session.set_selection(Selection {
        active: Some(active),
        selected: BTreeSet::from([active]),
        anchor: Some(active),
        extent: None,
    });
    host.s = Some(session);
    host.targets.clear();
    if c.select.is_empty() {
        host.targets.push(active);
    } else {
        for &i in &c.select {
            host.targets.push(all[i]);
        }
    }
    host.time = c.time;
    host.base = LegacyTimebase::new(Vec::new(), c.fps);
    host.caret = (c.caret_from, c.caret_to);
}

fn pointer_of(kind: &str, rest: &str) -> Pointer {
    let mut tokens = rest.split_whitespace();
    let mut p = Pointer {
        x: tokens.next().unwrap().parse().unwrap(),
        y: tokens.next().unwrap().parse().unwrap(),
        kind: match kind {
            "press" => PointerKind::Press,
            "release" => PointerKind::Release,
            _ => PointerKind::Move,
        },
        ..Pointer::default()
    };
    for word in tokens {
        if word == "shift" {
            p.shift = true;
            continue;
        }
        let b = match word {
            "left" => PointerButton::Left,
            "right" => PointerButton::Right,
            _ => PointerButton::Middle,
        };
        if p.kind != PointerKind::Move {
            p.button = b;
        }
        if p.kind != PointerKind::Release {
            p.left_down = p.left_down || b == PointerButton::Left;
            p.right_down = p.right_down || b == PointerButton::Right;
            p.middle_down = p.middle_down || b == PointerButton::Middle;
        }
    }
    p
}

fn legacy_key(k: &str, shift: bool, control: bool, alt: bool, family: Family) -> Key {
    let mut key = Key {
        key: if k == "Delete" {
            keys::DELETE
        } else {
            k.as_bytes().first().copied().unwrap_or(0) as i32
        },
        shift,
        control,
        alt,
        ..Key::default()
    };
    let vector = matches!(family, Family::VectorClip | Family::Drawing);
    let letter = if k.len() == 1 { "ADWS".find(k) } else { None };
    let end_letter = if k.len() == 1 && family == Family::Move {
        "JLIK".find(k)
    } else {
        None
    };
    let alt_alone = alt && !control && !shift;
    let nudged = if vector {
        letter.is_some() && !(control && k == "A")
    } else {
        (letter.is_some() || end_letter.is_some()) && !alt_alone
    };
    if !nudged {
        return key;
    }
    const ARROWS: [i32; 4] = [keys::LEFT, keys::RIGHT, keys::UP, keys::DOWN];
    key.key = ARROWS[letter.or(end_letter).unwrap()];
    key.control = false;
    key.alt = end_letter.is_some();
    key
}

fn editor_text(host: &TestHost<'_>, c: &Case) -> String {
    let active = host.active_line().unwrap();
    let line = line_of(host.s.as_ref().unwrap(), active);
    let tl = c.tl && !line.translation.is_empty();
    if let Some(g) = host.g.as_ref()
        && let Some(staged) = g.staged(active, tl)
    {
        return String::from_utf8_lossy(staged).into_owned();
    }
    String::from_utf8_lossy(if tl { &line.translation } else { &line.text }).into_owned()
}

struct Departure {
    entry: &'static str,
    case_name: &'static str,
    step: usize,
    line: usize,
    expected: &'static str,
}

const DEPARTURES: [Departure; 6] = [
    Departure {
        entry: "T3-scale-vector-clip",
        case_name: "scale-several-preserve-proportions",
        step: 1,
        line: 2,
        expected: "{\\fscy120\\fscx120\\pos(768,252)\\clip(2,m -384 -216 l -264 -216 -264 -96 -384 -96)}Third",
    },
    Departure {
        entry: "T3-scale-vector-clip",
        case_name: "scale-several-preserve-proportions",
        step: 2,
        line: 2,
        expected: "{\\fscy121\\fscx121\\pos(766.4,249.6)\\clip(2,m -403 -226 l -282 -226 -282 -105 -403 -105)}Third",
    },
    Departure {
        entry: "T3-change-org-end",
        case_name: "rotz-org-several",
        step: 0,
        line: 1,
        expected: "{\\an7\\org(40,50)\\frz30}Second",
    },
    Departure {
        entry: "T3-rotz-rect-clip",
        case_name: "rotz-several-preserve",
        step: 1,
        line: 1,
        expected: "{\\pos(1050.922,777.889)\\clip(m 521 -265 l 667 -128 530 18 384 -119)\\frz1.941}Second",
    },
    Departure {
        entry: "T3-org-zoom",
        case_name: "rotz-zoom-org",
        step: 1,
        line: 0,
        expected: "{\\org(972,552)\\pos(960,540)}Zoom",
    },
    Departure {
        entry: "T3-change-org-end, T3-org-zoom",
        case_name: "rotz-zoom-org",
        step: 1,
        line: 1,
        expected: "{\\pos(30,40)\\org(112,112)}Other",
    },
];

fn departure_for(case_name: &str, step: usize, line: usize) -> Option<&'static Departure> {
    DEPARTURES
        .iter()
        .find(|d| d.case_name == case_name && d.step == step && d.line == line)
}

enum ReplayTool {
    Scale(ScaleTool),
    RotZ(RotationZTool),
    RotXY(RotationXYTool),
}

impl ReplayTool {
    fn as_tool(&self) -> &dyn VisualTool {
        match self {
            Self::Scale(t) => t,
            Self::RotZ(t) => t,
            Self::RotXY(t) => t,
        }
    }

    fn as_tool_mut(&mut self) -> &mut dyn VisualTool {
        match self {
            Self::Scale(t) => t,
            Self::RotZ(t) => t,
            Self::RotXY(t) => t,
        }
    }

    fn set_toggled(&mut self, bits: i32, host: Option<&mut dyn VisualHost>) {
        match self {
            Self::Scale(t) => t.set_toggled(bits, host),
            Self::RotZ(t) => t.set_toggled(bits, host),
            Self::RotXY(t) => t.set_toggled(bits, host),
        }
    }

    fn editor_caret(&self) -> (isize, isize) {
        match self {
            Self::Scale(t) => t.editor_caret(),
            Self::RotZ(t) => t.editor_caret(),
            Self::RotXY(t) => t.editor_caret(),
        }
    }
}

fn flush_host_reset(tool: &mut dyn VisualTool, host: &mut TestHost<'_>) {
    if host.needs_reset {
        host.needs_reset = false;
        if !tool.keeps_state_after_commit() {
            tool.reset(host);
        }
    }
}

fn send_event(tool: &mut dyn VisualTool, host: &mut TestHost<'_>, event: &str) {
    let (kind, rest) = event.split_once(' ').unwrap();
    tool.pointer(&pointer_of(kind, rest), host);
    flush_host_reset(tool, host);
}

#[derive(Default)]
struct ReplayTotals {
    states: i32,
    departed: usize,
    unchanged_releases: Vec<String>,
}

fn replay<F>(
    cases: &[Case],
    observations: &BTreeMap<String, Vec<Value>>,
    measure: Option<&dyn TextMeasurePort>,
    mut at_state: F,
) -> ReplayTotals
where
    F: FnMut(&Case, usize, &Value, &ReplayTool) -> bool,
{
    assert_eq!(cases.len(), observations.len());
    let mut totals = ReplayTotals::default();
    for c in cases {
        let steps = observations
            .get(&c.name)
            .unwrap_or_else(|| panic!("missing observations for {}", c.name));
        let mut host = TestHost {
            measure_port: measure,
            ..TestHost::default()
        };
        set_up(&mut host, c);
        assert_eq!(host.v.video_rect(), c.rect, "{}", c.name);
        assert_eq!(host.v.zoom_move(), c.zoom_move, "{}", c.name);
        assert_eq!(host.v.zoom_scale(), c.zoom_scale, "{}", c.name);
        let mut tool: Option<ReplayTool> = None;
        let mut step = 0usize;
        let mut no_step_sends = 0usize;
        let mut no_step_history = 0usize;
        let mut previous_lines: Option<Value> = None;
        let mut previous_sent = 0usize;
        let mut previous_history = 0usize;
        let mut several = !c.select.is_empty() && !(c.select.len() == 1 && c.select[0] == c.active);
        for op in &c.ops {
            let mut tokens = op.split_whitespace();
            let kind = tokens.next().unwrap();
            if kind == "tool" {
                let name = tokens.next().unwrap();
                let bits: i32 = tokens.next().unwrap().parse().unwrap();
                let mut t = match name {
                    "scale" => {
                        let mut s = ScaleTool::default();
                        s.set_toggled(bits, None);
                        ReplayTool::Scale(s)
                    }
                    "rotz" => {
                        let mut z = RotationZTool::default();
                        z.set_toggled(bits, None);
                        ReplayTool::RotZ(z)
                    }
                    _ => {
                        let mut xy = RotationXYTool::default();
                        xy.set_toggled(bits, None);
                        ReplayTool::RotXY(xy)
                    }
                };
                t.as_tool_mut().selected(&mut host);
                t.as_tool_mut().reset(&mut host);
                tool = Some(t);
            } else if kind == "option" {
                let bits: i32 = tokens.next().unwrap().parse().unwrap();
                let t = tool.as_mut().unwrap();
                t.set_toggled(bits, Some(&mut host));
                flush_host_reset(t.as_tool_mut(), &mut host);
            } else if kind == "active" {
                let i: usize = tokens.next().unwrap().parse().unwrap();
                let id = ids(host.s.as_ref().unwrap())[i];
                host.s.as_mut().unwrap().set_selection(Selection {
                    active: Some(id),
                    selected: BTreeSet::from([id]),
                    anchor: Some(id),
                    extent: None,
                });
                host.targets = vec![id];
            } else if kind == "setvisual" {
                host.caret = (c.caret_from, c.caret_to);
                tool.as_mut().unwrap().as_tool_mut().reset(&mut host);
            } else if kind == "select" {
                let all = ids(host.s.as_ref().unwrap());
                host.targets.clear();
                let mut picked = Vec::new();
                for t in tokens {
                    let i: usize = t.parse().unwrap();
                    picked.push(i);
                    host.targets.push(all[i]);
                }
                several = !(picked.len() == 1 && picked[0] == c.active);
            } else if kind == "press" || kind == "move" || kind == "release" {
                let rest = op.split_once(' ').unwrap().1;
                let t = tool.as_mut().unwrap();
                t.as_tool_mut().pointer(&pointer_of(kind, rest), &mut host);
                flush_host_reset(t.as_tool_mut(), &mut host);
            } else if kind == "key" {
                let k = tokens.next().unwrap();
                let mut shift = false;
                let mut control = false;
                let mut alt = false;
                for word in tokens {
                    shift = shift || word == "shift";
                    alt = alt || word == "alt";
                    control = control || word == "ctrl";
                }
                let t = tool.as_mut().unwrap();
                let key = legacy_key(k, shift, control, alt, t.as_tool().family());
                let _ = t.as_tool_mut().key(&key, &mut host);
                flush_host_reset(t.as_tool_mut(), &mut host);
            } else if kind == "draw" {
                let _ = tool.as_ref().unwrap().as_tool().overlay(&host);
            } else if kind == "state" {
                assert!(step < steps.len(), "{} step {step}", c.name);
                let o = &steps[step];
                step += 1;
                totals.states += 1;
                let ctx = format!("{} step {}", c.name, step - 1);
                let lines = o["lines"].as_array().unwrap();
                let all = ids(host.s.as_ref().unwrap());
                assert_eq!(lines.len(), all.len(), "{ctx}");
                for (i, id) in all.iter().enumerate() {
                    let l = lines[i].as_array().unwrap();
                    let obs_text = l[0].as_str().unwrap();
                    let obs_tl = l[1].as_str().unwrap();
                    let cur = line_of(host.s.as_ref().unwrap(), *id);
                    let cur_text = String::from_utf8_lossy(&cur.text);
                    let cur_tl = String::from_utf8_lossy(&cur.translation);
                    if let Some(d) = departure_for(&c.name, step - 1, i) {
                        totals.departed += 1;
                        assert_ne!(
                            obs_text, d.expected,
                            "{ctx}: {}: legacy's text is the old evidence",
                            d.entry
                        );
                        assert_eq!(cur_text, d.expected, "{ctx}: {}, line {i}", d.entry);
                        assert_eq!(cur_tl, obs_tl, "{ctx}: line {i}");
                        continue;
                    }
                    assert_eq!(cur_text, obs_text, "{ctx}: line {i}");
                    assert_eq!(cur_tl, obs_tl, "{ctx}: line {i}");
                }
                let caret = o["caret"].as_array().unwrap();
                let legacy_caret = (
                    caret[0].as_i64().unwrap() as isize,
                    caret[1].as_i64().unwrap() as isize,
                );
                let t = tool.as_ref().unwrap();
                if !several {
                    assert_eq!(
                        editor_text(&host, c),
                        o["editor"].as_str().unwrap(),
                        "{ctx}"
                    );
                    assert_eq!(t.editor_caret(), legacy_caret, "{ctx}: the tool's caret");
                }
                if host.g.is_none() {
                    assert_eq!(
                        (host.caret.0 as isize, host.caret.1 as isize),
                        legacy_caret,
                        "{ctx}: the editor's caret"
                    );
                }
                let strings = |v: &Value| -> Vec<String> {
                    v.as_array()
                        .unwrap()
                        .iter()
                        .map(|e| e.as_str().unwrap().to_owned())
                        .collect()
                };
                let mut legacy_sent = strings(&o["sent"]);
                let mut legacy_history = strings(&o["history"]);
                if step > 1 && previous_lines.as_ref() == Some(&o["lines"]) {
                    let sends = legacy_sent.len() - previous_sent;
                    let marks = legacy_history.len() - previous_history;
                    if sends + marks > 0 {
                        totals
                            .unchanged_releases
                            .push(format!("{} step {}", c.name, step - 1));
                    }
                    no_step_sends += sends;
                    no_step_history += marks;
                }
                previous_lines = Some(o["lines"].clone());
                previous_sent = legacy_sent.len();
                previous_history = legacy_history.len();
                legacy_sent.truncate(legacy_sent.len() - no_step_sends);
                legacy_history.truncate(legacy_history.len() - no_step_history);
                assert_eq!(host.history, legacy_history, "{ctx}");
                assert_eq!(host.sent, legacy_sent, "{ctx}");
                let obs_log = strings(&o["log"]);
                assert_eq!(host.logged.len(), obs_log.len(), "{ctx}");
                if at_state(c, step - 1, o, t) {
                    continue;
                }
                match t {
                    ReplayTool::Scale(s) => {
                        assert_eq!(s.from(), json_pair(&o["from"]), "{ctx}");
                        assert_eq!(s.to(), json_pair(&o["to"]), "{ctx}");
                        assert_eq!(s.scale(), json_pair(&o["scale"]), "{ctx}");
                        assert_eq!(s.arrow_lengths(), json_pair(&o["arrowLengths"]), "{ctx}");
                        let r = o["sizingRectangle"].as_array().unwrap();
                        for (i, item) in r.iter().enumerate().take(4) {
                            assert_eq!(
                                s.sizing_rectangle()[i],
                                json_pair(item),
                                "{ctx} corner {i}"
                            );
                        }
                        assert_eq!(s.original_size(), json_pair(&o["originalSize"]), "{ctx}");
                        assert_eq!(s.border(), json_pair(&o["border"]), "{ctx}");
                        assert_eq!(
                            s.rectangle_visible(),
                            o["rectangleVisible"].as_bool().unwrap(),
                            "{ctx}"
                        );
                        assert_eq!(
                            s.original_rectangle_visible(),
                            o["originalRectangleVisible"].as_bool().unwrap(),
                            "{ctx}"
                        );
                    }
                    ReplayTool::RotZ(z) => {
                        assert_eq!(z.from(), json_pair(&o["from"]), "{ctx}");
                        assert_eq!(z.to(), json_pair(&o["to"]), "{ctx}");
                        assert_eq!(z.org(), json_pair(&o["org"]), "{ctx}");
                        assert_eq!(z.lastmove(), json_pair(&o["lastmove"]), "{ctx}");
                        assert_eq!(z.last_angle(), json_f32(&o["lastAngle"]), "{ctx}");
                        assert_eq!(
                            z.has_two_points(),
                            o["hasTwoPoints"].as_bool().unwrap(),
                            "{ctx}"
                        );
                        let tp = o["twoPoints"].as_array().unwrap();
                        let vis = o["visibility"].as_array().unwrap();
                        for i in 0..2 {
                            let v = vis[i].as_bool().unwrap();
                            assert_eq!(z.visibility()[i], v, "{ctx}");
                            if v {
                                assert_eq!(z.two_points()[i], json_pair(&tp[i]), "{ctx}");
                            }
                        }
                    }
                    ReplayTool::RotXY(xy) => {
                        assert_eq!(xy.from(), json_pair(&o["from"]), "{ctx}");
                        assert_eq!(xy.to(), json_pair(&o["to"]), "{ctx}");
                        assert_eq!(xy.org(), json_pair(&o["org"]), "{ctx}");
                        assert_eq!(xy.angle(), json_pair(&o["angle"]), "{ctx}");
                        assert_eq!(xy.old_angle(), json_pair(&o["oldAngle"]), "{ctx}");
                        assert_eq!(xy.firstmove(), json_pair(&o["firstmove"]), "{ctx}");
                        assert_eq!(xy.kind(), o["type"].as_i64().unwrap() as i32, "{ctx}");
                        assert_eq!(xy.an(), o["an"].as_i64().unwrap() as i32, "{ctx}");
                    }
                }
            }
        }
        assert_eq!(step, steps.len(), "{}", c.name);
    }
    totals
}

fn case_with(name: &str, from: &str, to: &str) -> Case {
    let mut c = case_named(name);
    let at = c.lines[0].find(from).unwrap();
    c.lines[0].replace_range(at..at + from.len(), to);
    c
}

fn assert_near_pt(a: PointF, b: PointF, tol: f32) {
    assert!((a.x - b.x).abs() <= tol, "x: {} vs {}", a.x, b.x);
    assert!((a.y - b.y).abs() <= tol, "y: {} vs {}", a.y, b.y);
}

fn text_of(host: &TestHost<'_>) -> String {
    String::from_utf8_lossy(&line_of(host.s.as_ref().unwrap(), host.active_line().unwrap()).text)
        .into_owned()
}

fn row_text(host: &TestHost<'_>, row: usize) -> String {
    let s = host.s.as_ref().unwrap();
    let all = ids(s);
    String::from_utf8_lossy(&line_of(s, all[row]).text).into_owned()
}

fn value_of(tool: &dyn VisualTool, host: &dyn VisualHost, name: &str) -> ToolValue {
    tool.values(host)
        .into_iter()
        .find(|v| v.name == name)
        .unwrap_or_default()
}

fn value_text(tool: &dyn VisualTool, host: &dyn VisualHost, name: &str) -> String {
    value_of(tool, host, name).text
}

// parity: VisualTransformText.GetfloatAndNumbersFollowLegacy
#[test]
fn getfloat_and_numbers_follow_legacy() {
    assert_eq!(transform::getfloat3(150.0), "150");
    assert_eq!(transform::getfloat3(98.9), "98.9");
    assert_eq!(transform::getfloat3(1.0006), "1.001");
    assert_eq!(transform::getfloat3(1.0005), "1");
    assert_eq!(transform::getfloat3(-0.0001), "-0");
    assert_eq!(transform::getfloat(960.0, "6.0f"), "960");
    assert_eq!(transform::getfloat(10.5, "5.0f"), "10");
    assert_eq!(transform::to_double("12px"), None);
    assert_eq!(transform::to_double(" 12.5"), Some(12.5));
    assert_eq!(transform::atof("-3.5x"), -3.5);
    assert_eq!(transform::atoi("8an"), 8);
}

// parity: VisualTransformText.ReplaceAllAddsTheFirstBlocksTag
#[test]
fn replace_all_adds_the_first_blocks_tag() {
    let find = transform::TagFind::default();
    let mut text = "Hello{\\fscx50}x".to_owned();
    let n = find.replace_all(
        transform::TagPattern::NumberTag("fscx"),
        "fscx",
        &mut text,
        |d, out| {
            *out = if d.finding.is_empty() {
                "100".to_owned()
            } else {
                "200".to_owned()
            };
        },
        true,
    );
    assert_eq!(n, 1);
    assert_eq!(text, "{\\fscx100}Hello{\\fscx200}x");
}

// parity: VisualTransformText.ClipRewritesKeepTheScaleAndTheRectangle
#[test]
fn clip_rewrites_keep_the_scale_and_the_rectangle() {
    let mut find = transform::TagFind::default();
    let mut vector = "{\\clip(2,m 0 0 l 200 0 200 100 0 100)}A".to_owned();
    transform::change_clip_scale(&mut find, &mut vector, PointF::new(50.0, 25.0), 2.0, 2.0);
    assert_eq!(vector, "{\\clip(2,m -100 -50 l 300 -50 300 150 -100 150)}A");

    let mut unscaled = "{\\iclip(m 10 10 l 20 10 20 20)}A".to_owned();
    transform::change_clip_scale(&mut find, &mut unscaled, PointF::new(10.0, 10.0), 2.0, 1.0);
    assert_eq!(unscaled, "{\\iclip(m 10 10 l 30 10 30 20)}A");

    let mut rect = "{\\clip(100,50,300,150)}A".to_owned();
    transform::change_clip_rotation_z(&mut find, &mut rect, PointF::new(0.0, 0.0), 0.0, 1.0);
    assert_eq!(rect, "{\\clip(m 100 50 l 300 50 300 150 100 150)}A");
    transform::change_clip_rotation_z(&mut find, &mut rect, PointF::new(0.0, 0.0), 0.0, 1.0);
    assert_eq!(rect, "{\\clip(m 100 50 l 300 50 300 150 100 150)}A");
}

// parity: VisualTransformText.RectangleClipDropsValuesPastTheFourth
#[test]
fn rectangle_clip_drops_values_past_the_fourth() {
    let mut find = transform::TagFind::default();
    let mut scaled = "{\\clip(100,50,300,150,7,9)}A".to_owned();
    transform::change_clip_scale(&mut find, &mut scaled, PointF::new(0.0, 0.0), 1.0, 1.0);
    assert_eq!(scaled, "{\\clip(m 100 50 l 300 50 300 150 100 150)}A");
    let mut doubled = "{\\iclip(100,50,300,150,7,9,11)}A".to_owned();
    transform::change_clip_scale(&mut find, &mut doubled, PointF::new(100.0, 50.0), 2.0, 2.0);
    assert_eq!(doubled, "{\\iclip(m 100 50 l 500 50 500 250 100 250)}A");
    let mut turned = "{\\clip(100,50,300,150,7)}A".to_owned();
    transform::change_clip_rotation_z(&mut find, &mut turned, PointF::new(0.0, 0.0), 0.0, 1.0);
    assert_eq!(turned, "{\\clip(m 100 50 l 300 50 300 150 100 150)}A");

    for bad in ["{\\clip(100,50,x,150)}A", "{\\clip(100,50,300,150,x)}A"] {
        let mut text = bad.to_owned();
        transform::change_clip_scale(&mut find, &mut text, PointF::new(0.0, 0.0), 2.0, 2.0);
        assert_eq!(text, bad);
        transform::change_clip_rotation_z(&mut find, &mut text, PointF::new(0.0, 0.0), 1.0, 0.0);
        assert_eq!(text, bad);
    }
}

// parity: VisualTransformText.ChangeOrgReplacesALaterOrgExactly
#[test]
fn change_org_replaces_a_later_org_exactly() {
    let c = case_named("rotz-org-several");
    let mut host = TestHost::default();
    set_up(&mut host, &c);
    let ctx = transform::Context::from_host(&host, true);
    let line = line_of(host.s.as_ref().unwrap(), host.active_line().unwrap()).clone();
    for (before, after) in [
        (
            "{\\an7\\org(10,20)\\frz30}Second",
            "{\\an7\\org(40,50)\\frz30}Second",
        ),
        (
            "{\\pos(30,40)\\org(100,100)}Other",
            "{\\pos(30,40)\\org(130,130)}Other",
        ),
        ("{\\org(1,2)}x", "{\\org(31,32)}x"),
    ] {
        let mut find = transform::TagFind::default();
        let mut text = before.to_owned();
        transform::change_org(&ctx, &mut find, &mut text, &line, 30.0, 30.0, &mut |_| {});
        assert_eq!(text, after);
    }
}

// parity: VisualTransformEdit.TwoPointsHoldWithChangeAll
#[test]
fn two_points_hold_with_change_all() {
    let c = case_named("rotz-two-points");
    let mut host = TestHost::default();
    set_up(&mut host, &c);
    let mut tool = RotationZTool::default();
    tool.set_toggled(1 | 2, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(tool.has_two_points());
    tool.set_toggled(1, Some(&mut host));
    assert!(tool.has_two_points());
    tool.set_toggled(2, Some(&mut host));
    assert!(!tool.has_two_points());
    tool.set_toggled(3, Some(&mut host));
    assert!(tool.has_two_points());
}

// parity: VisualCapture.ReplaysTheLegacyT3Probe
#[test]
fn replays_the_legacy_t3_probe() {
    let cases = read_cases();
    let observations = read_observations(
        "tests/fixtures/legacy-observations/local-t3-visual-20261005/observations.jsonl",
    );
    let totals = replay(&cases, &observations, None, |_, _, _, _| false);
    assert!(totals.states > 70);
    assert_eq!(totals.departed, DEPARTURES.len());
    assert_eq!(
        totals.unchanged_releases,
        vec![
            "scale-rectangle step 4".to_owned(),
            "rotz-two-points step 1".to_owned(),
            "rotz-two-points step 5".to_owned(),
        ]
    );
}

// parity: VisualCapture.ReplaysTheLegacyT3MeasureProbe
#[test]
fn replays_the_legacy_t3_measure_probe() {
    let observations = read_observations(
        "tests/fixtures/legacy-observations/local-t3-measure-20261012/observations.jsonl",
    );
    let mut measure = CapturedMeasure::default();
    for steps in observations.values() {
        for o in steps {
            for e in o["extents"].as_array().unwrap() {
                assert!(e["ok"].as_bool().unwrap());
                measure.answers.insert(
                    MeasureKey::from_json(e),
                    TextExtents {
                        width: e["width"].as_f64().unwrap(),
                        height: e["height"].as_f64().unwrap(),
                        descent: e["descent"].as_f64().unwrap(),
                        ext_lead: e["extlead"].as_f64().unwrap(),
                    },
                );
            }
        }
    }
    let cases = read_cases_from("tests/fixtures/legacy-cases/inputs/visual-t3-measure-cases.txt");
    let mut border_departure = 0;
    let totals = replay(&cases, &observations, Some(&measure), |c, step, o, tool| {
        let legacy: Vec<MeasureKey> = o["extents"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| !e["text"].as_str().unwrap().is_empty())
            .map(MeasureKey::from_json)
            .collect();
        assert_eq!(
            *measure.calls.lock().unwrap(),
            legacy,
            "{} step {step}: the pieces measured",
            c.name
        );
        measure.calls.lock().unwrap().clear();
        if c.name != "measure-empty-line" || step != 1 {
            return false;
        }
        border_departure += 1;
        let ReplayTool::Scale(s) = tool else {
            panic!("expected ScaleTool");
        };
        let legacy_border = json_pair(&o["border"]);
        assert_eq!(legacy_border, PointF::new(13.0, 13.0));
        assert_eq!(s.border(), PointF::new(0.0, 0.0));
        assert_eq!(s.original_size(), json_pair(&o["originalSize"]));
        assert_eq!(s.from(), json_pair(&o["from"]));
        assert_eq!(s.scale(), json_pair(&o["scale"]));
        let r = o["sizingRectangle"].as_array().unwrap();
        let half = PointF::new(legacy_border.x / 2.0, legacy_border.y / 2.0);
        let top_left = json_pair(&r[2]);
        let bottom_right = json_pair(&r[3]);
        assert_eq!(
            s.sizing_rectangle()[2],
            PointF::new(top_left.x + half.x, top_left.y + half.y)
        );
        assert_eq!(
            s.sizing_rectangle()[3],
            PointF::new(bottom_right.x - half.x, bottom_right.y - half.y)
        );
        assert_eq!(
            s.original_rectangle_visible(),
            o["originalRectangleVisible"].as_bool().unwrap()
        );
        true
    });
    assert_eq!(totals.states, 65);
    assert_eq!(border_departure, 1);
    assert_eq!(totals.departed, 0);
    assert!(totals.unchanged_releases.is_empty());
}

// parity: VisualTransformEdit.ARefusedCommitLeavesTheCaretAndTheText
#[test]
fn a_refused_commit_leaves_the_caret_and_the_text() {
    for name in [
        "scale-width-left-drag",
        "rotz-drag",
        "rotxy-left-right-middle",
    ] {
        let mut c = case_named(name);
        c.caret_from = 7;
        c.caret_to = 7;
        let mut host = TestHost::default();
        set_up(&mut host, &c);
        let mut tool = if name.starts_with("scale") {
            ReplayTool::Scale(ScaleTool::default())
        } else if name.starts_with("rotz") {
            ReplayTool::RotZ(RotationZTool::default())
        } else {
            ReplayTool::RotXY(RotationXYTool::default())
        };
        tool.as_tool_mut().selected(&mut host);
        tool.as_tool_mut().reset(&mut host);
        let handles = |t: &ReplayTool| -> (PointF, (isize, isize)) {
            match t {
                ReplayTool::Scale(s) => (s.to(), s.editor_caret()),
                ReplayTool::RotZ(z) => (z.to(), z.editor_caret()),
                ReplayTool::RotXY(xy) => (xy.to(), xy.editor_caret()),
            }
        };
        let before = handles(&tool);
        let text = text_of(&host);
        let steps = host.s.as_ref().unwrap().history_size();
        let at = |x: i32, y: i32, kind: PointerKind, down: bool| Pointer {
            x,
            y,
            kind,
            button: PointerButton::Left,
            left_down: down,
            ..Pointer::default()
        };
        let press = if name.starts_with("rotxy") {
            (100, 100)
        } else {
            (420, 180)
        };
        tool.as_tool_mut()
            .pointer(&at(press.0, press.1, PointerKind::Press, true), &mut host);
        let mut mv = at(press.0 + 40, press.1 + 30, PointerKind::Move, true);
        mv.button = PointerButton::None;
        tool.as_tool_mut().pointer(&mv, &mut host);
        assert!(host.g.as_ref().is_some_and(Gesture::has_changes), "{name}");
        assert_ne!(handles(&tool).1, before.1, "{name}");
        host.refuse = Some(CommandRefusal::StaleRevision);
        tool.as_tool_mut().pointer(
            &at(press.0 + 40, press.1 + 30, PointerKind::Release, false),
            &mut host,
        );
        assert!(host.g.is_none(), "{name}");
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps, "{name}");
        assert_eq!(text_of(&host), text, "{name}");
        assert!(host.sent.is_empty(), "{name}");
        assert_eq!(host.caret, (7, 7), "{name}");
        assert_eq!(handles(&tool), before, "{name}");
    }
}

// parity: VisualTransformEdit.AReleaseThatChangesNoLineRecordsNothing
#[test]
fn a_release_that_changes_no_line_records_nothing() {
    for name in ["scale-several-lines", "rotz-org-several", "rotxy-several"] {
        let c = case_named(name);
        let mut host = TestHost::default();
        set_up(&mut host, &c);
        let mut tool: Option<ReplayTool> = None;
        let mut last_release = String::new();
        for op in &c.ops {
            let mut tokens = op.split_whitespace();
            let kind = tokens.next().unwrap();
            if kind == "tool" {
                let tname = tokens.next().unwrap();
                let bits: i32 = tokens.next().unwrap().parse().unwrap();
                let mut t = match tname {
                    "scale" => {
                        let mut s = ScaleTool::default();
                        s.set_toggled(bits, None);
                        ReplayTool::Scale(s)
                    }
                    "rotz" => {
                        let mut z = RotationZTool::default();
                        z.set_toggled(bits, None);
                        ReplayTool::RotZ(z)
                    }
                    _ => {
                        let mut xy = RotationXYTool::default();
                        xy.set_toggled(bits, None);
                        ReplayTool::RotXY(xy)
                    }
                };
                t.as_tool_mut().selected(&mut host);
                t.as_tool_mut().reset(&mut host);
                tool = Some(t);
            } else if kind == "press" || kind == "move" || kind == "release" {
                let rest = op.split_once(' ').unwrap().1;
                let t = tool.as_mut().unwrap();
                t.as_tool_mut().pointer(&pointer_of(kind, rest), &mut host);
                flush_host_reset(t.as_tool_mut(), &mut host);
                if kind == "release" {
                    last_release = rest.to_owned();
                }
            }
        }
        assert!(!host.history.is_empty(), "{name}");
        let texts = |h: &TestHost<'_>| -> Vec<Vec<u8>> {
            let s = h.s.as_ref().unwrap();
            ids(s)
                .into_iter()
                .map(|id| line_of(s, id).text.clone())
                .collect()
        };
        let before = texts(&host);
        let steps = host.s.as_ref().unwrap().history_size();
        let recorded = host.history.clone();
        let cid = host.s.as_ref().unwrap().content_id();
        host.s.as_mut().unwrap().mark_saved(cid);
        let t = tool.as_mut().unwrap();
        for kind in ["press", "release"] {
            t.as_tool_mut()
                .pointer(&pointer_of(kind, &last_release), &mut host);
            flush_host_reset(t.as_tool_mut(), &mut host);
        }
        assert!(host.g.is_none(), "{name}");
        assert_eq!(texts(&host), before, "{name}");
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps, "{name}");
        assert_eq!(host.history, recorded, "{name}");
        assert!(!host.s.as_ref().unwrap().is_dirty(), "{name}");
    }
}

// parity: VisualOverlay.RotationZDrawsLegacysRingAndHandle
#[test]
fn rotation_z_draws_legacys_ring_and_handle() {
    let c = case_with(
        "rotz-drag",
        "{\\pos(960,540)}Turn",
        "{\\pos(960,540)\\org(1200,600)\\frz30}Turn",
    );
    let mut host = TestHost::default();
    set_up(&mut host, &c);
    let mut tool = RotationZTool::default();
    tool.set_toggled(0, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    let org = PointF::new(400.0, 200.0);
    let from = PointF::new(320.0, 180.0);
    assert_near_pt(tool.org(), org, 1e-3);
    assert_near_pt(tool.from(), from, 1e-3);
    assert_eq!(tool.lastmove().y, 30.0);
    let o = tool.overlay(&host);
    let rad: f32 = 0.017453292;
    let radius = (80.0_f32 * 80.0 + 20.0 * 20.0).sqrt() + 40.0;
    assert_eq!(o.polygons.len(), 1);
    let ring = &o.polygons[0];
    assert_eq!(ring.fill, 0xAA121150);
    assert_eq!(ring.points.len(), 362);
    for j in 0..181 {
        let a = (j * 2) as f32 * rad;
        assert_near_pt(
            ring.points[j],
            PointF::new(
                org.x + (radius + 10.0) * a.sin(),
                org.y + (radius + 10.0) * a.cos(),
            ),
            1e-3,
        );
        assert_near_pt(
            ring.points[361 - j],
            PointF::new(org.x + radius * a.sin(), org.y + radius * a.cos()),
            1e-3,
        );
    }
    let mut area = 0.0_f64;
    for i in 0..ring.points.len() {
        let a = ring.points[i];
        let b = ring.points[(i + 1) % ring.points.len()];
        area += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
    }
    let gon = 90.0 * (2.0 * std::f64::consts::PI / 180.0).sin();
    let expected_area = gon * ((f64::from(radius) + 10.0).powi(2) - f64::from(radius).powi(2));
    assert!((area.abs() / 2.0 - expected_area).abs() <= 0.5);
    assert_eq!(o.lines.len(), 360 + 3 + 3);
    for j in 0..180 {
        let outer = &o.lines[2 * j];
        let inner = &o.lines[2 * j + 1];
        assert_eq!(outer.argb, 0xAAFF0000);
        assert_eq!(inner.argb, 0xAAFF0000);
        assert_near_pt(outer.from, ring.points[j], 1e-3);
        assert_near_pt(outer.to, ring.points[j + 1], 1e-3);
        assert_near_pt(inner.from, ring.points[361 - j], 1e-3);
        assert_near_pt(inner.to, ring.points[360 - j], 1e-3);
    }
    let xx1 = org.x + (radius - 40.0) * (30.0 * rad).sin();
    let yy1 = org.y + (radius - 40.0) * (30.0 * rad).cos();
    let l = &o.lines[360..];
    assert_eq!(l[0].width, 10.0);
    assert_eq!(l[0].argb, 0xAAFF0000);
    assert_near_pt(l[0].from, PointF::new(xx1 - 5.0, yy1), 1e-3);
    assert_near_pt(l[0].to, PointF::new(xx1 + 5.0, yy1), 1e-3);
    assert_near_pt(l[1].from, org, 1e-3);
    assert_near_pt(l[1].to, PointF::new(xx1, yy1), 1e-3);
    assert_near_pt(
        l[2].from,
        PointF::new(
            xx1 + radius * (120.0 * rad).sin(),
            yy1 + radius * (120.0 * rad).cos(),
        ),
        1e-3,
    );
    assert_near_pt(
        l[2].to,
        PointF::new(
            xx1 + radius * (-60.0 * rad).sin(),
            yy1 + radius * (-60.0 * rad).cos(),
        ),
        1e-3,
    );
    assert_near_pt(l[3].from, PointF::new(org.x - 10.0, org.y), 1e-3);
    assert_near_pt(l[3].to, PointF::new(org.x + 10.0, org.y), 1e-3);
    assert_near_pt(l[4].from, PointF::new(org.x, org.y - 10.0), 1e-3);
    assert_near_pt(l[4].to, PointF::new(org.x, org.y + 10.0), 1e-3);
    assert_near_pt(l[5].from, org, 1e-3);
    assert_near_pt(l[5].to, tool.to(), 1e-3);
    for line in &l[1..6] {
        assert_eq!(line.width, 2.0);
        assert_eq!(line.argb, 0xFFBB0000);
    }
}

// parity: VisualOverlay.RotationXYGridProjectsAsD3DX
#[test]
fn rotation_xy_grid_projects_as_d3dx() {
    let w = 640.0_f32;
    let h = 360.0_f32;
    let rad: f32 = 0.017453292;
    let ys = 1.0 / (60.0 * rad).tan();
    let xs = ys / (w / h);
    let org = PointF::new(400.0, 150.0);
    let expected = |x: f32, y: f32, d: f32| {
        PointF::new(org.x + x * xs / d * w / 2.0, org.y - y * ys / d * h / 2.0)
    };
    let mut p = XYProjection {
        width: w,
        height: h,
        org,
        from: org,
        ..XYProjection::default()
    };
    let mut o = Overlay::default();
    draw_xy_grid(&mut o, &p, 2);
    assert_eq!(o.lines.len(), 44 + 3);
    assert_eq!(o.polygons.len(), 3 * 4);
    let mut g = 1.0_f32 / 12.0;
    for k in 0..11 {
        let j = 25.0 - 5.0 * k as f32;
        let l = &o.lines[4 * k..4 * k + 4];
        assert_near_pt(l[0].from, expected(j, -30.0, 17.2), 1e-3);
        assert_near_pt(l[0].to, expected(j, 0.0, 17.2), 1e-3);
        assert_near_pt(l[1].to, expected(j, 30.0, 17.2), 1e-3);
        assert_near_pt(l[2].from, expected(-30.0, j, 17.2), 1e-3);
        assert_near_pt(l[3].to, expected(30.0, j, 17.2), 1e-3);
        let rgb: u32 = if k == 5 { 0xFF9B24 } else { 0x7A3924 };
        for line in l {
            assert_eq!(line.argb, (((g * 155.0) as i32 as u32) << 24) | rgb);
        }
        g += 1.0 / 12.0;
    }
    assert_near_pt(o.lines[44].from, expected(0.0, 9.0, 17.2), 1e-3);
    assert_near_pt(o.lines[44].to, org, 1e-3);
    assert_near_pt(o.lines[45].to, expected(9.0, 0.0, 17.2), 1e-3);
    assert_near_pt(o.lines[46].to, expected(0.0, 0.0, 17.2 + 9.0), 1e-3);
    for line in &o.lines[44..47] {
        assert_eq!(line.argb, 0xFFBB0000);
    }
    assert_near_pt(o.polygons[0].points[0], expected(0.0, 10.0, 17.2), 1e-3);
    let mut o9 = Overlay::default();
    draw_xy_grid(&mut o9, &p, 9);
    assert_near_pt(o9.lines[44].from, expected(0.0, -9.0, 17.2), 1e-3);
    assert_near_pt(o9.lines[45].to, expected(-9.0, 0.0, 17.2), 1e-3);
    p.angle = PointF::new(30.0, 0.0);
    let c30 = (30.0 * rad).cos();
    let s30 = (30.0 * rad).sin();
    assert_near_pt(
        project_xy(&p, 10.0, 0.0, 0.0).unwrap(),
        expected(10.0 * c30, 0.0, 17.2 + 10.0 * s30),
        1e-3,
    );
    assert_near_pt(
        project_xy(&p, -10.0, 0.0, 0.0).unwrap(),
        expected(-10.0 * c30, 0.0, 17.2 - 10.0 * s30),
        1e-3,
    );
    p.angle = PointF::new(0.0, 30.0);
    assert_near_pt(
        project_xy(&p, 0.0, 10.0, 0.0).unwrap(),
        expected(0.0, 10.0 * c30, 17.2 + 10.0 * s30),
        1e-3,
    );
    p.angle = PointF::new(90.0, 0.0);
    assert!(project_xy(&p, -20.0, 0.0, 0.0).is_none());
    p.angle = PointF::new(0.0, 0.0);
    p.from = PointF::new(320.0, 180.0);
    assert_near_pt(
        project_xy(&p, 0.0, 0.0, 0.0).unwrap(),
        expected((320.0 - org.x) / w * 60.0, (org.y - 180.0) / h * 60.0, 17.2),
        1e-3,
    );
}

// parity: VisualTransformPointer.ScaleArrowEndsShowTheirAxisShape
#[test]
fn scale_arrow_ends_show_their_axis_shape() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-width-left-drag"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(6, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert_eq!(tool.to(), PointF::new(420.0, 280.0));
    for (at, shape) in [
        ("move 420 280", PointerShape::Sizing),
        ("move 430 289", PointerShape::Sizing),
        ("move 420 180", PointerShape::SizeWE),
        ("move 411 171", PointerShape::SizeWE),
        ("move 320 280", PointerShape::SizeNS),
        ("move 500 50", PointerShape::Arrow),
    ] {
        send_event(&mut tool, &mut host, at);
        assert_eq!(host.pointer_shape(), shape, "{at}");
        send_event(&mut tool, &mut host, "move 500 50");
        assert_eq!(host.pointer_shape(), PointerShape::Arrow, "{at}");
    }
    send_event(&mut tool, &mut host, "move 420 280");
    send_event(&mut tool, &mut host, "move 420 185");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "move 500 50");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualTransformPointer.ScaleDragsShowTheScaledAxis
#[test]
fn scale_drags_show_the_scaled_axis() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-width-left-drag"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(6, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "press 420 180 left");
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut tool, &mut host, "move 470 185 left");
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut tool, &mut host, "release 470 185 left");
    assert_eq!(tool.to().x, 470.0);
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut tool, &mut host, "move 600 50");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 600 50 right");
    assert_eq!(host.pointer_shape(), PointerShape::SizeNS);
    send_event(&mut tool, &mut host, "release 600 50 right");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 600 50 middle");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "release 600 50 middle");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 600 50 left shift");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "release 600 50 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualTransformPointer.ScaleShiftChangesTheShapeOnlyDuringADrag
#[test]
fn scale_shift_changes_the_shape_only_during_a_drag() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-width-left-drag"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(6, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    for (at, shape) in [
        ("move 500 50", PointerShape::Arrow),
        ("move 501 50 shift", PointerShape::Arrow),
        ("move 502 50", PointerShape::Arrow),
        ("move 420 180", PointerShape::SizeWE),
        ("move 421 180 shift", PointerShape::SizeWE),
        ("move 422 180", PointerShape::SizeWE),
        ("move 500 50", PointerShape::Arrow),
    ] {
        send_event(&mut tool, &mut host, at);
        assert_eq!(host.pointer_shape(), shape, "{at}");
    }
    send_event(&mut tool, &mut host, "press 600 50 left");
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut tool, &mut host, "move 610 50 left shift");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "move 640 70 left shift");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    assert!((tool.to().x - 640.0).abs() >= 11.0);
    send_event(&mut tool, &mut host, "release 640 70 left shift");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "move 641 70 shift");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "move 642 70");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);

    let mut ends = TestHost::default();
    set_up(&mut ends, &case_named("scale-width-left-drag"));
    let mut grabbed = ScaleTool::default();
    grabbed.set_toggled(6, None);
    grabbed.selected(&mut ends);
    grabbed.reset(&mut ends);
    send_event(&mut grabbed, &mut ends, "press 420 180 left");
    assert_eq!(ends.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut grabbed, &mut ends, "move 420 180 left shift");
    assert_eq!(ends.pointer_shape(), PointerShape::Sizing);
    send_event(&mut grabbed, &mut ends, "release 420 180 left shift");
    assert_eq!(ends.pointer_shape(), PointerShape::SizeWE);

    let mut linked = TestHost::default();
    set_up(&mut linked, &case_named("scale-width-left-drag"));
    let mut proportions = ScaleTool::default();
    proportions.set_toggled(6 | 64, None);
    proportions.selected(&mut linked);
    proportions.reset(&mut linked);
    send_event(&mut proportions, &mut linked, "move 420 180");
    assert_eq!(linked.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut proportions, &mut linked, "move 421 180 shift");
    assert_eq!(linked.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut proportions, &mut linked, "move 422 180");
    assert_eq!(linked.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut proportions, &mut linked, "press 422 180 left");
    assert_eq!(linked.pointer_shape(), PointerShape::Sizing);
    send_event(&mut proportions, &mut linked, "move 422 180 left shift");
    assert_eq!(linked.pointer_shape(), PointerShape::Sizing);
    send_event(&mut proportions, &mut linked, "release 422 180 left shift");
    assert_eq!(linked.pointer_shape(), PointerShape::SizeWE);
}

// parity: VisualTransformPointer.ScaleRectanglesEdgesAndCornersShowTheirResizeShapes
#[test]
fn scale_rectangles_edges_and_corners_show_their_resize_shapes() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-rectangle"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(7, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "press 300 150 left");
    send_event(&mut tool, &mut host, "move 400 200 left");
    send_event(&mut tool, &mut host, "release 400 200 left");
    assert!(tool.rectangle_visible());
    assert_eq!(host.pointer_shape(), PointerShape::SizeNWSE);
    for (at, shape) in [
        ("move 300 175", PointerShape::SizeWE),
        ("move 400 175", PointerShape::SizeWE),
        ("move 350 150", PointerShape::SizeNS),
        ("move 350 200", PointerShape::SizeNS),
        ("move 300 150", PointerShape::SizeNWSE),
        ("move 400 200", PointerShape::SizeNWSE),
        ("move 400 150", PointerShape::SizeNESW),
        ("move 300 200", PointerShape::SizeNESW),
        ("move 350 175", PointerShape::Arrow),
    ] {
        send_event(&mut tool, &mut host, at);
        assert_eq!(host.pointer_shape(), shape, "{at}");
        send_event(&mut tool, &mut host, "move 600 300");
        assert_eq!(host.pointer_shape(), PointerShape::Arrow, "{at}");
    }
    send_event(&mut tool, &mut host, "move 400 175");
    send_event(&mut tool, &mut host, "press 400 175 left");
    send_event(&mut tool, &mut host, "move 450 100 left");
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut tool, &mut host, "release 450 100 left");
    send_event(&mut tool, &mut host, "move 600 300");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);

    let mut other = TestHost::default();
    set_up(&mut other, &case_named("scale-original-rectangle"));
    let mut original = ScaleTool::default();
    original.set_toggled(55, None);
    original.selected(&mut other);
    original.reset(&mut other);
    send_event(&mut original, &mut other, "press 50 50 right");
    send_event(&mut original, &mut other, "move 150 100 right");
    send_event(&mut original, &mut other, "release 150 100 right");
    assert!(original.original_rectangle_visible());
    send_event(&mut original, &mut other, "move 50 75");
    assert_eq!(other.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut original, &mut other, "move 120 100");
    assert_eq!(other.pointer_shape(), PointerShape::SizeNS);
    send_event(&mut original, &mut other, "move 120 75");
    assert_eq!(other.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualTransformPointer.ALeftDragInsideOnlyTheOriginalRectangleMovesIt
#[test]
fn a_left_drag_inside_only_the_original_rectangle_moves_it() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-original-rectangle"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(55, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "press 300 150 left");
    send_event(&mut tool, &mut host, "move 400 200 left");
    send_event(&mut tool, &mut host, "release 400 200 left");
    send_event(&mut tool, &mut host, "press 50 50 right");
    send_event(&mut tool, &mut host, "move 150 100 right");
    send_event(&mut tool, &mut host, "release 150 100 right");
    assert!(tool.rectangle_visible());
    assert!(tool.original_rectangle_visible());
    let before = *tool.sizing_rectangle();

    send_event(&mut tool, &mut host, "press 100 75 left");
    send_event(&mut tool, &mut host, "move 120 85 left");
    send_event(&mut tool, &mut host, "release 120 85 left");

    let after = *tool.sizing_rectangle();
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1], before[1]);
    assert!(after[2].x > before[2].x);
    assert!(after[2].y > before[2].y);
    assert!(((after[3].x - after[2].x) - (before[3].x - before[2].x)).abs() <= 1e-4);
}

// parity: VisualTransformHandles.ScalesRectanglesAreNamedInsideAndOnTheirEdges
#[test]
fn scales_rectangles_are_named_inside_and_on_their_edges() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-original-rectangle"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(55, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "press 300 150 left");
    send_event(&mut tool, &mut host, "move 400 200 left");
    send_event(&mut tool, &mut host, "release 400 200 left");
    send_event(&mut tool, &mut host, "press 50 50 right");
    send_event(&mut tool, &mut host, "move 150 100 right");
    send_event(&mut tool, &mut host, "release 150 100 right");
    assert!(tool.rectangle_visible());
    assert!(tool.original_rectangle_visible());
    let o = tool.overlay(&host);
    assert_eq!(named_handle_at(&o, PointF::new(350.0, 175.0)), Some(3));
    assert_eq!(named_handle_at(&o, PointF::new(100.0, 75.0)), Some(4));
    assert_eq!(named_handle_at(&o, PointF::new(400.0, 175.0)), Some(3));
    assert_eq!(named_handle_at(&o, PointF::new(600.0, 300.0)), None);
}

// parity: VisualTransformPointer.RotationZDragsShowTheFourWayShape
#[test]
fn rotation_z_drags_show_the_four_way_shape() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("rotz-drag"));
    let mut tool = RotationZTool::default();
    tool.set_toggled(0, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "move 320 180");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 420 180 left");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "move 380 250 left");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "release 380 250 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 320 180 left");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "release 330 190 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualTransformPointer.RotationZTwoPointsShowTheFourWayShapeFromTheSecond
#[test]
fn rotation_z_two_points_show_the_four_way_shape_from_the_second() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("rotz-two-points"));
    let mut tool = RotationZTool::default();
    tool.set_toggled(1, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "press 100 100 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "release 100 100 left");
    send_event(&mut tool, &mut host, "press 300 200 left");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "release 300 200 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 301 199 left");
    assert_eq!(host.pointer_shape(), PointerShape::Sizing);
    send_event(&mut tool, &mut host, "release 310 150 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "press 50 300 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    send_event(&mut tool, &mut host, "release 50 300 left");
}

// parity: VisualTransformPointer.RotationXYDragsShowTheTurnedAxis
#[test]
fn rotation_xy_drags_show_the_turned_axis() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("rotxy-left-right-middle"));
    let mut tool = RotationXYTool::default();
    tool.set_toggled(-1, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    send_event(&mut tool, &mut host, "move 100 100");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    for (button, shape) in [
        ("left", PointerShape::SizeWE),
        ("right", PointerShape::SizeNS),
        ("middle", PointerShape::Sizing),
    ] {
        send_event(&mut tool, &mut host, &format!("press 100 100 {button}"));
        assert_eq!(host.pointer_shape(), shape, "{button}");
        send_event(&mut tool, &mut host, &format!("move 130 120 {button}"));
        assert_eq!(host.pointer_shape(), shape, "{button}");
        send_event(&mut tool, &mut host, &format!("release 130 120 {button}"));
        assert_eq!(host.pointer_shape(), PointerShape::Arrow, "{button}");
    }
    send_event(&mut tool, &mut host, "press 320 180 left");
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    send_event(&mut tool, &mut host, "release 330 180 left");
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: VisualTransformValues.TypedAndScrubbedValuesAreOneStepEach
#[test]
fn typed_and_scrubbed_values_are_one_step_each() {
    let escape = |host: &mut TestHost<'_>, tool: &mut dyn VisualTool| {
        host.cancel_gesture();
        tool.reset(host);
    };
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("scale-width-left-drag"));
        let mut tool = ScaleTool::default();
        tool.set_toggled(6, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        let x = value_of(&tool, &host, "fscx");
        assert!(x.editable);
        assert_eq!(x.label, "X");
        assert_eq!(x.unit, "%");
        assert_eq!(x.text, "100");
        assert!(!tool.set_value("fscx", "abc", &mut host, ValueEdit::Commit));
        assert!(!tool.set_value("fscx", "1e100", &mut host, ValueEdit::Commit));
        assert!(!tool.set_value("fscx", "-5", &mut host, ValueEdit::Sample));
        assert!(host.g.is_none());
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
        assert!(tool.set_value("fscx", "150", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(host.g.is_none());
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(text_of(&host).contains("\\fscx150"), "{}", text_of(&host));
        assert_eq!(value_of(&tool, &host, "fscx").text, "150");
        assert!(tool.set_value("fscy", "110", &mut host, ValueEdit::Sample));
        assert!(host.g.is_some());
        assert!(tool.set_value("fscy", "120", &mut host, ValueEdit::Sample));
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(!text_of(&host).contains("\\fscy"), "{}", text_of(&host));
        assert!(tool.set_value("fscy", "120", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(host.g.is_none());
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
        assert!(text_of(&host).contains("\\fscy120"), "{}", text_of(&host));
        assert!(text_of(&host).contains("\\fscx150"), "{}", text_of(&host));
        let before = text_of(&host);
        assert!(tool.set_value("fscx", "10", &mut host, ValueEdit::Sample));
        assert!(host.g.is_some());
        escape(&mut host, &mut tool);
        assert_eq!(text_of(&host), before);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
        assert_eq!(value_of(&tool, &host, "fscx").text, "150");
    }
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotz-drag"));
        let mut tool = RotationZTool::default();
        tool.set_toggled(0, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        assert_eq!(value_of(&tool, &host, "frz").unit, "\u{00b0}");
        assert_eq!(value_of(&tool, &host, "orgx").group, "Origin");
        assert!(tool.set_value("frz", "30", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(text_of(&host).contains("\\frz30"), "{}", text_of(&host));
        assert_eq!(value_of(&tool, &host, "frz").text, "30");
        let before = text_of(&host);
        assert!(tool.set_value("frz", "45", &mut host, ValueEdit::Sample));
        assert!(host.g.is_some());
        escape(&mut host, &mut tool);
        assert_eq!(text_of(&host), before);
        assert_eq!(value_of(&tool, &host, "frz").text, "30");
        assert!(tool.set_value("orgx", "100", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
        assert!(
            text_of(&host).contains("\\org(100,540)"),
            "{}",
            text_of(&host)
        );
        assert!(text_of(&host).contains("\\frz30"), "{}", text_of(&host));
        assert_eq!(value_of(&tool, &host, "orgx").text, "100");
        assert_eq!(value_of(&tool, &host, "orgy").text, "540");
    }
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotxy-left-right-middle"));
        let mut tool = RotationXYTool::default();
        tool.set_toggled(0, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        assert_eq!(value_of(&tool, &host, "frx").text, "10");
        assert!(tool.set_value("fry", "20", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(text_of(&host).contains("\\fry20"), "{}", text_of(&host));
        assert!(text_of(&host).contains("\\frx10"), "{}", text_of(&host));
        assert!(tool.set_value("frx", "-15", &mut host, ValueEdit::Sample));
        assert!(host.g.is_some());
        assert!(tool.set_value("frx", "-15", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
        assert!(text_of(&host).contains("\\frx345"), "{}", text_of(&host));
        assert!(text_of(&host).contains("\\fry20"), "{}", text_of(&host));
        assert_eq!(value_of(&tool, &host, "frx").text, "345");
        assert_eq!(value_of(&tool, &host, "fry").text, "20");
    }
}

// parity: VisualTransformValues.BatchAnglesStartFromTheActiveLine
#[test]
fn batch_angles_start_from_the_active_line() {
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotz-several-preserve"));
        let all = ids(host.s.as_ref().unwrap());
        host.targets = vec![all[1], all[0]];
        let mut tool = RotationZTool::default();
        tool.set_toggled(2, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert_eq!(value_text(&tool, &host, "frz"), "10");
        assert!(tool.set_value("frz", "20", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\frz20"),
            "{}",
            row_text(&host, 0)
        );
        assert!(
            row_text(&host, 1).contains("\\frz55"),
            "{}",
            row_text(&host, 1)
        );
        assert_eq!(value_text(&tool, &host, "frz"), "20");
        assert!(tool.set_value("frz", "30", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\frz30"),
            "{}",
            row_text(&host, 0)
        );
        assert!(
            row_text(&host, 1).contains("\\frz65"),
            "{}",
            row_text(&host, 1)
        );
    }
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotxy-several"));
        let all = ids(host.s.as_ref().unwrap());
        host.targets = vec![all[0], all[1]];
        let mut tool = RotationXYTool::default();
        tool.set_toggled(0, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert_eq!(value_text(&tool, &host, "fry"), "5");
        assert!(tool.set_value("fry", "15", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\fry15"),
            "{}",
            row_text(&host, 0)
        );
        assert!(
            row_text(&host, 1).contains("\\fry50"),
            "{}",
            row_text(&host, 1)
        );
        assert_eq!(value_text(&tool, &host, "fry"), "15");
        assert!(tool.set_value("fry", "25", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\fry25"),
            "{}",
            row_text(&host, 0)
        );
        assert!(
            row_text(&host, 1).contains("\\fry60"),
            "{}",
            row_text(&host, 1)
        );
    }
}

// parity: VisualTransformValues.AnglesOfSeveralTurnsAreInOneTurn
#[test]
fn angles_of_several_turns_are_in_one_turn() {
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotz-drag"));
        let mut tool = RotationZTool::default();
        tool.set_toggled(0, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert!(tool.set_value("frz", "-721", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\frz359"),
            "{}",
            row_text(&host, 0)
        );
        assert_eq!(value_text(&tool, &host, "frz"), "359");
    }
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotxy-left-right-middle"));
        let mut tool = RotationXYTool::default();
        tool.set_toggled(0, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert!(tool.set_value("frx", "-735", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\frx345"),
            "{}",
            row_text(&host, 0)
        );
        assert!(tool.set_value("fry", "1090", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert!(
            row_text(&host, 0).contains("\\fry10"),
            "{}",
            row_text(&host, 0)
        );
    }
}

// parity: VisualTransformValues.ChangeAllFromAZeroScaleIsRefused
#[test]
fn change_all_from_a_zero_scale_is_refused() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-width-left-drag"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(6 | 32, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(tool.set_value("fscx", "0", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert!(text_of(&host).contains("\\fscx0"), "{}", text_of(&host));
    tool.reset(&mut host);
    tool.reset(&mut host);
    assert!(!tool.set_value("fscx", "150", &mut host, ValueEdit::Commit));
    assert!(!tool.set_value("fscx", "150", &mut host, ValueEdit::Sample));
    assert!(host.g.is_none());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert!(!text_of(&host).contains("nan"), "{}", text_of(&host));
    assert!(tool.set_value("fscy", "120", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
    assert!(!text_of(&host).contains("nan"), "{}", text_of(&host));
}

// parity: VisualTransformValues.ChangeAllRefusesARatioThatOverflows
#[test]
fn change_all_refuses_a_ratio_that_overflows() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-width-left-drag"));
    let active = host.active_line().unwrap();
    assert!(host.s.as_mut().unwrap().edit_draft(
        active,
        &DraftChange {
            text: Some(b"{\\fscx0.0000000000000000000000000000000000001\\fscy100}x".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(host.s.as_mut().unwrap().commit_draft());
    let mut tool = ScaleTool::default();
    tool.set_toggled(6 | 32, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(!tool.set_value("fscx", "100000000", &mut host, ValueEdit::Commit));
    assert!(!tool.set_value("fscx", "100000000", &mut host, ValueEdit::Sample));
    assert!(host.g.is_none());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
    assert!(!text_of(&host).contains("inf"), "{}", text_of(&host));
    assert!(tool.set_value("fscy", "120", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert!(!text_of(&host).contains("inf"), "{}", text_of(&host));
}

// parity: VisualTransformValues.ChangeAllScrubsStartFromTheGesturesText
#[test]
fn change_all_scrubs_start_from_the_gestures_text() {
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("scale-width-left-drag"));
        let mut tool = ScaleTool::default();
        tool.set_toggled(6 | 32, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert_eq!(value_text(&tool, &host, "fscx"), "100");
        let steps = host.s.as_ref().unwrap().history_size();
        assert!(tool.set_value("fscx", "110", &mut host, ValueEdit::Sample));
        assert!(tool.set_value("fscx", "120", &mut host, ValueEdit::Sample));
        assert!(tool.set_value("fscx", "120", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(text_of(&host).contains("\\fscx120"), "{}", text_of(&host));
        assert_eq!(value_text(&tool, &host, "fscx"), "120");
    }
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotz-drag"));
        let mut tool = RotationZTool::default();
        tool.set_toggled(2, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert!(tool.set_value("frz", "10", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        assert!(tool.set_value("frz", "20", &mut host, ValueEdit::Sample));
        assert!(tool.set_value("frz", "30", &mut host, ValueEdit::Sample));
        assert!(tool.set_value("frz", "30", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(text_of(&host).contains("\\frz30"), "{}", text_of(&host));
        assert_eq!(value_text(&tool, &host, "frz"), "30");
    }
    {
        let mut host = TestHost::default();
        set_up(&mut host, &case_named("rotxy-left-right-middle"));
        let mut tool = RotationXYTool::default();
        tool.set_toggled(0, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert!(tool.set_value("fry", "10", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        assert!(tool.set_value("fry", "20", &mut host, ValueEdit::Sample));
        assert!(tool.set_value("fry", "30", &mut host, ValueEdit::Sample));
        assert!(tool.set_value("fry", "30", &mut host, ValueEdit::Commit));
        flush_host_reset(&mut tool, &mut host);
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        assert!(text_of(&host).contains("\\fry30"), "{}", text_of(&host));
        assert_eq!(value_text(&tool, &host, "fry"), "30");
    }
}

// parity: VisualTransformValues.BatchScaleValuesTakeTheirOwnAxisRatio
#[test]
fn batch_scale_values_take_their_own_axis_ratio() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-several-lines"));
    let all = ids(host.s.as_ref().unwrap());
    host.targets = all;
    let mut tool = ScaleTool::default();
    tool.set_toggled(32, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert_eq!(value_text(&tool, &host, "fscx"), "100");
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(tool.set_value("fscx", "50", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(row_text(&host, 0), "{\\fscx50\\pos(960,540)}Active");
    assert_eq!(row_text(&host, 1), "{\\fscx75}Second{\\fscx20}x");
    assert_eq!(row_text(&host, 2), "{\\fscx50\\fscy70}Third");
    assert_eq!(value_text(&tool, &host, "fscx"), "50");
    assert!(tool.set_value("fscy", "120", &mut host, ValueEdit::Sample));
    assert!(tool.set_value("fscy", "150", &mut host, ValueEdit::Sample));
    assert!(tool.set_value("fscy", "150", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
    assert!(
        row_text(&host, 0).contains("\\fscx50"),
        "{}",
        row_text(&host, 0)
    );
    assert_eq!(row_text(&host, 1), "{\\fscy75\\fscx75}Second{\\fscx20}x");
    assert!(
        row_text(&host, 2).contains("\\fscx50\\fscy105"),
        "{}",
        row_text(&host, 2)
    );
}

// parity: VisualTransformValues.AProportionalScrubThroughZeroKeepsTheProportion
#[test]
fn a_proportional_scrub_through_zero_keeps_the_proportion() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("scale-width-left-drag"));
    let mut tool = ScaleTool::default();
    tool.set_toggled(6 | 64, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert_eq!(value_text(&tool, &host, "fscy"), "100");
    assert!(tool.set_value("fscx", "50", &mut host, ValueEdit::Sample));
    assert!(tool.set_value("fscx", "0", &mut host, ValueEdit::Sample));
    assert!(tool.set_value("fscx", "10", &mut host, ValueEdit::Sample));
    assert!(tool.set_value("fscx", "10", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert!(host.g.is_none());
    assert!(text_of(&host).contains("\\fscx10"), "{}", text_of(&host));
    assert!(text_of(&host).contains("\\fscy10"), "{}", text_of(&host));
}

// parity: VisualTransformValues.TheOriginIsTypedWithTwoPointsOn
#[test]
fn the_origin_is_typed_with_two_points_on() {
    let mut host = TestHost::default();
    set_up(&mut host, &case_named("rotz-two-points"));
    let mut tool = RotationZTool::default();
    tool.set_toggled(1, None);
    tool.selected(&mut host);
    tool.reset(&mut host);
    assert!(tool.has_two_points());
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(tool.set_value("orgx", "100", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut tool, &mut host);
    assert!(host.g.is_none());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert!(text_of(&host).contains("\\org(100,"), "{}", text_of(&host));
}
