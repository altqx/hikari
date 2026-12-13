use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId, SharedLine};
use hikari_visual_tools::{
    Family, Gesture, HandleColours, IntRect, LegacyTimebase, PointF, PointerShape, RotationXYTool,
    RotationZTool, ScaleTool, SourceGeometry, ToolNotice, ToolValue, ValueEdit, VideoView,
    VisualHost, VisualTool, family_info,
};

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

fn flush_host_reset(tool: &mut dyn VisualTool, host: &mut TestHost<'_>) {
    if host.needs_reset {
        host.needs_reset = false;
        if !tool.keeps_state_after_commit() {
            tool.reset(host);
        }
    }
}

fn text_of(host: &TestHost<'_>) -> String {
    String::from_utf8_lossy(&line_of(host.s.as_ref().unwrap(), host.active_line().unwrap()).text)
        .into_owned()
}

fn value_of(tool: &dyn VisualTool, host: &dyn VisualHost, name: &str) -> ToolValue {
    tool.values(host)
        .into_iter()
        .find(|v| v.name == name)
        .unwrap_or_default()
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
