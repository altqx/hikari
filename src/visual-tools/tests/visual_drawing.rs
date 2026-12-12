use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection};
use hikari_seams::JoinType;
use hikari_shape::{Point, read_drawing};
use hikari_subtitle::{Document, Line, LineId, SharedLine};
use hikari_visual_tools::{
    BatchPicker, ClashAction, ClashChoice, DrawingTool, Family, Gesture, IntRect, Key, PointF,
    Pointer, PointerButton, PointerKind, PointerShape, Renamed, ShapeNameCheck, ShapePreset,
    ShapesEdition, ShapesStep, SourceGeometry, Tier, TierMark, ToolNotice, ToolOption,
    ToolOptionKind, ValueEdit, VectorEditor, VideoView, VisualHost, VisualTool, combine_tiers,
    default_shape_presets, default_shape_presets_text, items_in, keys, parse_shape_presets,
    same_name_ignoring_case, shape_list_choices, write_shape_presets,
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

fn load(text: &str) -> Document<SharedLine> {
    Document::new(load_ass(text.as_bytes()).document)
}

fn ids(s: &DocumentSession) -> Vec<LineId> {
    s.document().lines().map(|l| l.id).collect()
}

fn line(s: &DocumentSession, id: LineId) -> Line {
    (**s.document().line(id).unwrap()).clone()
}

fn legacy_key(k: &str, shift: bool, control: bool, alt: bool, family: Family) -> Key {
    let mut key = Key {
        key: if k == "Delete" {
            keys::DELETE
        } else {
            k.bytes().next().map_or(0, i32::from)
        },
        shift,
        control,
        alt,
        ..Key::default()
    };
    let vector = family == Family::VectorClip || family == Family::Drawing;
    let start = "ADWS";
    let end = "JLIK";
    let letter = (k.len() == 1).then(|| start.find(k)).flatten();
    let end_letter = (k.len() == 1 && family == Family::Move)
        .then(|| end.find(k))
        .flatten();
    let alt_alone = alt && !control && !shift;
    let nudged = if vector {
        letter.is_some() && !(control && k == "A")
    } else {
        (letter.is_some() || end_letter.is_some()) && !alt_alone
    };
    if !nudged {
        return key;
    }
    let arrows = [keys::LEFT, keys::RIGHT, keys::UP, keys::DOWN];
    key.key = arrows[letter.or(end_letter).unwrap()];
    key.control = false;
    key.alt = end_letter.is_some();
    key
}

struct TestHost {
    v: VideoView,
    s: Option<Box<DocumentSession>>,
    g: Option<Gesture>,
    picker: BatchPicker,
    changes: i32,
    bells: i32,
    notices: Vec<ToolNotice>,
    time_ms: i64,
    presets: Vec<ShapePreset>,
    pointer_shape: PointerShape,
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            v: VideoView::default(),
            s: None,
            g: None,
            picker: BatchPicker::default(),
            changes: 0,
            bells: 0,
            notices: Vec::new(),
            time_ms: 1500,
            presets: default_shape_presets(),
            pointer_shape: PointerShape::Arrow,
        }
    }
}

impl TestHost {
    fn set_shapes_file(&mut self, text: &str) {
        self.presets = parse_shape_presets(text);
    }

    fn cancel_with_tool(&mut self, tool: &mut dyn VisualTool) {
        self.g = None;
        tool.reset(self);
    }
}

impl VisualHost for TestHost {
    fn view(&self) -> &VideoView {
        &self.v
    }

    fn session(&self) -> Option<&DocumentSession> {
        self.s.as_deref()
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
        let Some(s) = self.s.as_deref() else {
            return Err(CommandRefusal::Invalid);
        };
        if self.g.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let r = Gesture::begin(s, targets, history)?;
        self.g = Some(r);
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
        let s = self.s.as_deref_mut().ok_or(CommandRefusal::Invalid)?;
        g.commit(s)
    }

    fn cancel_gesture(&mut self) {
        self.g = None;
    }

    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * (text.encode_utf16().count() as i32), 14)
    }

    fn tool_changed(&mut self) {
        self.changes += 1;
    }

    fn bell(&mut self) {
        self.bells += 1;
    }

    fn notice(&mut self, notice: ToolNotice) {
        self.notices.push(notice);
    }

    fn video_time_ms(&self) -> i64 {
        self.time_ms
    }

    fn shape_presets(&self) -> Option<&[ShapePreset]> {
        Some(&self.presets)
    }

    fn pointer_shape(&self) -> PointerShape {
        self.pointer_shape
    }

    fn set_pointer_shape(&mut self, shape: PointerShape) {
        self.pointer_shape = shape;
    }
}

#[derive(Default)]
struct CaseLine {
    text: String,
    translation: Option<String>,
    margin_l: i32,
    margin_r: i32,
    margin_v: i32,
}

#[derive(Default)]
struct Case {
    name: String,
    script_w: i32,
    script_h: i32,
    client_w: i32,
    client_h: i32,
    panel: i32,
    frame_w: i32,
    frame_h: i32,
    zoom_at: Option<(f32, i32, i32)>,
    video: IntRect,
    zoom: Option<(PointF, PointF)>,
    lines: Vec<CaseLine>,
    style: BTreeMap<String, String>,
    select: Vec<usize>,
    mode: i32,
    shapes_file: Option<String>,
    ops: Vec<String>,
}

fn read_cases() -> Vec<Case> {
    let path = repo_root().join("tests/fixtures/legacy-cases/inputs/drawing-cases.txt");
    let content = std::fs::read_to_string(&path).unwrap();
    let mut out = Vec::new();
    let mut c = Case {
        mode: 1,
        ..Case::default()
    };
    let mut tool_seen = false;
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, ' ');
        let key = parts.next().unwrap();
        let rest = parts.next().unwrap_or("");
        match key {
            "case" => {
                c = Case {
                    name: rest.trim().to_owned(),
                    mode: 1,
                    ..Case::default()
                };
                tool_seen = false;
            }
            "script" => {
                let nums: Vec<i32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                c.script_w = nums[0];
                c.script_h = nums[1];
            }
            "client" => {
                let nums: Vec<i32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                c.client_w = nums[0];
                c.client_h = nums[1];
                c.panel = nums[2];
            }
            "frame" => {
                let nums: Vec<i32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                c.frame_w = nums[0];
                c.frame_h = nums[1];
            }
            "zoomat" => {
                let toks: Vec<&str> = rest.split_whitespace().collect();
                c.zoom_at = Some((
                    toks[0].parse().unwrap(),
                    toks[1].parse().unwrap(),
                    toks[2].parse().unwrap(),
                ));
            }
            "video" => {
                let nums: Vec<i32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                c.video = IntRect {
                    left: nums[0],
                    top: nums[1],
                    right: nums[2],
                    bottom: nums[3],
                };
            }
            "zoom" => {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                c.zoom = Some((PointF::new(nums[0], nums[1]), PointF::new(nums[2], nums[3])));
            }
            "line" => {
                c.lines.push(CaseLine {
                    text: rest.to_owned(),
                    ..CaseLine::default()
                });
            }
            "tl" => {
                c.lines.last_mut().unwrap().translation = Some(rest.to_owned());
            }
            "margins" => {
                let nums: Vec<i32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                let last = c.lines.last_mut().unwrap();
                last.margin_l = nums[0];
                last.margin_r = nums[1];
                last.margin_v = nums[2];
            }
            "style" => {
                let mut sp = rest.splitn(2, ' ');
                let field = sp.next().unwrap().to_owned();
                let val = sp.next().unwrap_or("").to_owned();
                c.style.insert(field, val);
            }
            "shapesfile" => {
                let s = c.shapes_file.get_or_insert_with(String::new);
                s.push_str(rest);
                s.push('\n');
            }
            "select" => {
                c.select = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
            }
            "tool" => {
                tool_seen = true;
            }
            "mode" if !tool_seen => {
                c.mode = rest.trim().parse().unwrap();
            }
            "end" => {
                out.push(std::mem::take(&mut c));
            }
            _ => {
                c.ops.push(line.to_owned());
            }
        }
    }
    out
}

fn read_observations() -> Vec<Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-t5-drawing-20261005/observations.jsonl");
    let content = std::fs::read_to_string(&path).unwrap();
    content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

struct Departure {
    text: &'static str,
    editor: &'static str,
}

fn departure_for(case_name: &str, dump: i32) -> Option<Departure> {
    match (case_name, dump) {
        ("shapes-change-scale-new-tags", 1) => Some(Departure {
            text: "{\\an7\\pos(300,300)}Text",
            editor: "{\\fscy120\\fscx150\\p1\\an7\\pos(300,300)}m 1 1 l 301 1 301 181 1 181{\\p0}{Text}",
        }),
        ("shapes-change-scale-new-tags", 2) => Some(Departure {
            text: "{\\fscy120\\fscx150\\p1\\an7\\pos(300,300)}m 1 1 l 301 1 301 181 1 181{\\p0}{Text}",
            editor: "{\\fscy120\\fscx150\\p1\\an7\\pos(300,300)}m 1 1 l 301 1 301 181 1 181{\\p0}{Text}",
        }),
        ("shapes-change-scale-longer-tags", 1) => Some(Departure {
            text: "{\\fscx9300\\fscy9300\\an7\\pos(300,300)\\p1}m 1 1 l 30001 1 30001 30001 1 30001{\\p0}{After}",
            editor: "{\\fscx9300\\fscy9300\\an7\\pos(300,300)\\p1}m 1 1 l 30001 1 30001 30001 1 30001{\\p0}{After}",
        }),
        _ => None,
    }
}

struct Replay {
    host: TestHost,
    tool: DrawingTool,
    line_ids: Vec<LineId>,
    history_start: usize,
    pending_mode: i32,
    saved_file: String,
}

impl Replay {
    fn new(c: &Case) -> Self {
        let field = |name: &str, fallback: &str| -> String {
            c.style
                .get(name)
                .cloned()
                .unwrap_or_else(|| fallback.to_owned())
        };
        let mut script = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: {}\nPlayResY: {}\n",
            c.script_w, c.script_h
        );
        if c.lines.iter().any(|l| l.translation.is_some()) {
            script.push_str("TLMode: Yes\n");
        }
        script.push_str(&format!(
            "\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
             BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
             Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
             Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,{},{},0,{},1,2,2,{},{},{},{},1\n\
             \n[Events]\n",
            field("ScaleX", "100"),
            field("ScaleY", "100"),
            field("Angle", "0"),
            field("Alignment", "2"),
            field("MarginL", "0"),
            field("MarginR", "0"),
            field("MarginV", "0"),
        ));
        for l in &c.lines {
            script.push_str(&format!(
                "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,{},{},{},,x\n",
                l.margin_l, l.margin_r, l.margin_v
            ));
        }
        let mut document = load(&script);
        let all: Vec<LineId> = document.lines().map(|l| l.id).collect();
        for (i, l) in c.lines.iter().enumerate() {
            let mut rec = (**document.line(all[i]).unwrap()).clone();
            rec.text = l.text.as_bytes().to_vec();
            if let Some(tl) = &l.translation {
                rec.translation = tl.as_bytes().to_vec();
            }
            document.replace_line(SharedLine::new(rec));
        }
        let mut host = TestHost {
            s: Some(Box::new(DocumentSession::new(document, false))),
            ..TestHost::default()
        };
        let line_ids = ids(host.s.as_ref().unwrap());
        let history_start = host.s.as_ref().unwrap().history_size();
        let mut selected = BTreeSet::new();
        let mut picked = Vec::new();
        for &i in &c.select {
            selected.insert(line_ids[i]);
            picked.push(line_ids[i]);
        }
        if selected.is_empty() {
            selected.insert(line_ids[0]);
        }
        host.s.as_mut().unwrap().set_selection(Selection {
            active: Some(line_ids[0]),
            selected,
            anchor: Some(line_ids[0]),
            extent: None,
        });
        if picked.len() > 1 {
            host.picker.pick(picked);
        }
        host.v.set_client(c.client_w, c.client_h, c.panel);
        host.v.set_script(c.script_w, c.script_h);
        host.v.open(SourceGeometry {
            width: c.frame_w,
            height: c.frame_h,
            sar_num: 0,
            sar_den: 1,
        });
        if let Some((pct, x, y)) = c.zoom_at {
            host.v.zoom_at(pct, x, y);
        }
        if let Some(sf) = &c.shapes_file {
            host.set_shapes_file(sf);
        }
        Self {
            host,
            tool: DrawingTool::new(),
            line_ids,
            history_start,
            pending_mode: c.mode,
            saved_file: String::new(),
        }
    }

    fn render(&self) {
        let _ = self.tool.overlay(&self.host);
    }

    fn run(&mut self, op: &str, rest: &str) {
        let mut pointer = |kind: PointerKind, button: PointerButton| {
            let toks: Vec<&str> = rest.split_whitespace().collect();
            let x: i32 = toks[0].parse().unwrap();
            let y: i32 = toks[1].parse().unwrap();
            let flags = toks[2..].join(" ");
            let p = Pointer {
                kind,
                x,
                y,
                button,
                left_down: (kind == PointerKind::Press && button == PointerButton::Left)
                    || flags.contains("left"),
                control: flags.contains("ctrl"),
                shift: flags.contains("shift"),
                alt: flags.contains("alt"),
                ..Pointer::default()
            };
            self.tool.pointer(&p, &mut self.host);
            let _ = self.tool.overlay(&self.host);
        };
        match op {
            "setvisual" => {
                self.tool.editor_mut().mode = self.pending_mode;
                self.tool.reset(&mut self.host);
                self.render();
            }
            "mode" => {
                self.pending_mode = rest.trim().parse().unwrap();
            }
            "shape" => {
                let n: i32 = rest.trim().parse().unwrap();
                self.tool.set_option("shape", n, &mut self.host);
                self.render();
            }
            "time" => {
                self.host.time_ms = rest.trim().parse().unwrap();
                self.render();
            }
            "down" | "dclick" => pointer(PointerKind::Press, PointerButton::Left),
            "move" => pointer(PointerKind::Move, PointerButton::None),
            "up" => pointer(PointerKind::Release, PointerButton::Left),
            "rdown" => pointer(PointerKind::Press, PointerButton::Right),
            "rup" => pointer(PointerKind::Release, PointerButton::Right),
            "mdown" => pointer(PointerKind::Press, PointerButton::Middle),
            "mup" => pointer(PointerKind::Release, PointerButton::Middle),
            "wheel" => {
                let toks: Vec<i32> = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
                let p = Pointer {
                    kind: PointerKind::Wheel,
                    x: toks[0],
                    y: toks[1],
                    wheel_steps: toks[2],
                    ..Pointer::default()
                };
                self.tool.pointer(&p, &mut self.host);
                self.render();
            }
            "key" => {
                let toks: Vec<&str> = rest.split_whitespace().collect();
                let k = toks[0];
                let flags = toks[1..].join(" ");
                let mut key = legacy_key(
                    k,
                    flags.contains("shift"),
                    flags.contains("ctrl"),
                    flags.contains("alt"),
                    self.tool.family(),
                );
                self.tool.key(&key, &mut self.host);
                key.release = true;
                self.tool.key(&key, &mut self.host);
                self.render();
            }
            "activate" => {
                let i: usize = rest.trim().parse().unwrap();
                self.host.picker.clear();
                let id = self.line_ids[i];
                let mut sel = BTreeSet::new();
                sel.insert(id);
                self.host.s.as_mut().unwrap().set_selection(Selection {
                    active: Some(id),
                    selected: sel,
                    anchor: Some(id),
                    extent: None,
                });
                self.tool.reset(&mut self.host);
                self.render();
            }
            "savepresets" => {
                self.saved_file = format!("\u{FEFF}{}", write_shape_presets(&self.host.presets));
            }
            _ => {}
        }
    }

    fn editor_text(&self) -> String {
        let s = self.host.s.as_ref().unwrap();
        let active = s.selection().active.unwrap();
        let l = line(s, active);
        let tl = !l.translation.is_empty() && s.document().script_info(b"TLMode") == Some(b"Yes");
        if let Some(g) = &self.host.g
            && g.targets().len() == 1
            && let Some(staged) = g.staged(active, tl)
        {
            return String::from_utf8_lossy(staged).into_owned();
        }
        String::from_utf8_lossy(if tl { &l.translation } else { &l.text }).into_owned()
    }

    fn steps(&self) -> i32 {
        (self.host.s.as_ref().unwrap().history_size() - self.history_start) as i32
    }
}

fn compare_dump(r: &Replay, o: &Value, departure: Option<Departure>, ctx: &str) {
    let s = r.host.s.as_ref().unwrap();
    let multi = r.host.g.as_ref().is_some_and(|g| g.targets().len() > 1);
    let texts = o["texts"].as_array().unwrap();
    for (i, pair) in texts.iter().enumerate() {
        let l = line(s, r.line_ids[i]);
        let l_text = String::from_utf8_lossy(&l.text);
        if let Some(ref dep) = departure
            && i == 0
        {
            assert_eq!(l_text, dep.text, "{ctx} line {i}");
        } else {
            assert_eq!(l_text, pair[0].as_str().unwrap(), "{ctx} line {i}");
        }
        assert_eq!(
            String::from_utf8_lossy(&l.translation),
            pair[1].as_str().unwrap(),
            "{ctx} line {i} tl"
        );
    }
    if let Some(dep) = departure {
        assert_ne!(
            dep.editor,
            o["editor"].as_str().unwrap(),
            "{ctx} old evidence"
        );
        assert_eq!(r.editor_text(), dep.editor, "{ctx} editor");
    } else if !multi {
        assert_eq!(
            r.editor_text(),
            o["editor"].as_str().unwrap(),
            "{ctx} editor"
        );
    }
    assert_eq!(
        r.steps(),
        o["steps"].as_i64().unwrap() as i32,
        "{ctx} steps"
    );
    let history = o["history"].as_array().unwrap();
    if r.steps() > 0 && !history.is_empty() {
        assert_eq!(history.last().unwrap().as_str().unwrap(), "VISUAL_DRAWING");
        let last_name =
            String::from_utf8_lossy(&s.history_steps().last().unwrap().name).into_owned();
        assert_eq!(last_name, "Visual vector drawing tool", "{ctx} history");
    }
    assert_eq!(
        r.host.bells,
        o["bells"].as_i64().unwrap() as i32,
        "{ctx} bells"
    );
    assert_eq!(
        r.host.notices.len(),
        o["messages"].as_array().unwrap().len(),
        "{ctx} notices"
    );

    let e = r.tool.editor();
    let points = o["points"].as_array().unwrap();
    assert_eq!(e.points.len(), points.len(), "{ctx} points len");
    for (i, p) in points.iter().enumerate() {
        let p = p.as_array().unwrap();
        assert_eq!(
            e.points[i].x,
            p[0].as_f64().unwrap() as f32,
            "{ctx} pt {i} x"
        );
        assert_eq!(
            e.points[i].y,
            p[1].as_f64().unwrap() as f32,
            "{ctx} pt {i} y"
        );
        assert_eq!(
            e.points[i].kind.to_string(),
            p[2].as_str().unwrap(),
            "{ctx} pt {i} kind"
        );
        assert_eq!(
            e.points[i].start,
            p[3].as_i64().unwrap() == 1,
            "{ctx} pt {i} start"
        );
        assert_eq!(
            e.points[i].selected,
            p[4].as_i64().unwrap() == 1,
            "{ctx} pt {i} sel"
        );
    }
    assert_eq!(r.tool.body(), o["visual"].as_str().unwrap(), "{ctx} visual");
    assert_eq!(
        r.tool.vector_scale(),
        o["vectorScale"].as_i64().unwrap() as i32,
        "{ctx} vectorScale"
    );
    assert_eq!(e.mode, o["mode"].as_i64().unwrap() as i32, "{ctx} mode");
    assert_eq!(
        e.selecting(),
        o["selecting"].as_bool().unwrap(),
        "{ctx} selecting"
    );
    let coeff = o["coeff"].as_array().unwrap();
    let frame = r.tool.frame(&r.host);
    assert_eq!(
        frame.coeff_w,
        coeff[0].as_f64().unwrap() as f32,
        "{ctx} coeffW"
    );
    assert_eq!(
        frame.coeff_h,
        coeff[1].as_f64().unwrap() as f32,
        "{ctx} coeffH"
    );

    let d = &o["drawing"];
    assert_eq!(
        r.tool.position().x,
        d["x"].as_f64().unwrap() as f32,
        "{ctx} x"
    );
    assert_eq!(
        r.tool.position().y,
        d["y"].as_f64().unwrap() as f32,
        "{ctx} y"
    );
    assert_eq!(
        r.tool.scale().x,
        d["scale"][0].as_f64().unwrap() as f32,
        "{ctx} sx"
    );
    assert_eq!(
        r.tool.scale().y,
        d["scale"][1].as_f64().unwrap() as f32,
        "{ctx} sy"
    );
    assert_eq!(
        r.tool.alignment(),
        d["an"].as_i64().unwrap() as i32,
        "{ctx} an"
    );
    assert_eq!(r.tool.frz(), d["frz"].as_f64().unwrap() as f32, "{ctx} frz");
    assert_eq!(
        r.tool.org().x,
        d["org"][0].as_f64().unwrap() as f32,
        "{ctx} orgx"
    );
    assert_eq!(
        r.tool.org().y,
        d["org"][1].as_f64().unwrap() as f32,
        "{ctx} orgy"
    );
    let mv = r.tool.move_values();
    let move_arr = d["move"].as_array().unwrap();
    assert_eq!(mv[6], move_arr[6].as_f64().unwrap(), "{ctx} move[6]");
    let count = (move_arr[6].as_i64().unwrap() as usize).min(4);
    for i in 0..count {
        assert_eq!(mv[i], move_arr[i].as_f64().unwrap(), "{ctx} move[{i}]");
    }
    if mv[6] > 2.0 {
        assert_eq!(mv[4], move_arr[4].as_f64().unwrap(), "{ctx} move[4]");
        assert_eq!(mv[5], move_arr[5].as_f64().unwrap(), "{ctx} move[5]");
    }
    assert_eq!(
        r.tool.shape_selection(),
        d["shapeSelection"].as_i64().unwrap() as i32,
        "{ctx} shapeSel"
    );
    assert_eq!(
        r.tool.shape(),
        d["shape"].as_i64().unwrap() as i32,
        "{ctx} shape"
    );
    let rect = d["rect"].as_array().unwrap();
    assert_eq!(
        r.tool.rectangle(0).x,
        rect[0].as_f64().unwrap() as f32,
        "{ctx} r0x"
    );
    assert_eq!(
        r.tool.rectangle(0).y,
        rect[1].as_f64().unwrap() as f32,
        "{ctx} r0y"
    );
    assert_eq!(
        r.tool.rectangle(1).x,
        rect[2].as_f64().unwrap() as f32,
        "{ctx} r1x"
    );
    assert_eq!(
        r.tool.rectangle(1).y,
        rect[3].as_f64().unwrap() as f32,
        "{ctx} r1y"
    );
    assert_eq!(
        r.tool.rectangle_visible(),
        d["rectVisible"].as_bool().unwrap(),
        "{ctx} rectVisible"
    );
    assert_eq!(
        r.tool.shape_scale().x,
        d["shapeScale"][0].as_f64().unwrap() as f32,
        "{ctx} shapeScaleX"
    );
    assert_eq!(
        r.tool.shape_scale().y,
        d["shapeScale"][1].as_f64().unwrap() as f32,
        "{ctx} shapeScaleY"
    );
    assert_eq!(
        r.tool.shape_size().x,
        d["shapeSize"][0].as_f64().unwrap() as f32,
        "{ctx} shapeSizeX"
    );
    assert_eq!(
        r.tool.shape_size().y,
        d["shapeSize"][1].as_f64().unwrap() as f32,
        "{ctx} shapeSizeY"
    );
    assert_eq!(
        r.tool.shape_grabbed(),
        d["shapeGrabbed"].as_i64().unwrap() as i32,
        "{ctx} shapeGrabbed"
    );
    let shape_points = d["shapePoints"].as_array().unwrap();
    assert_eq!(
        r.tool.shape_points().len(),
        shape_points.len(),
        "{ctx} shapePoints"
    );
    for (i, p) in shape_points.iter().enumerate() {
        let p = p.as_array().unwrap();
        assert_eq!(
            r.tool.shape_points()[i].x,
            p[0].as_f64().unwrap() as f32,
            "{ctx} sp {i} x"
        );
        assert_eq!(
            r.tool.shape_points()[i].y,
            p[1].as_f64().unwrap() as f32,
            "{ctx} sp {i} y"
        );
        assert_eq!(
            r.tool.shape_points()[i].kind.to_string(),
            p[2].as_str().unwrap(),
            "{ctx} sp {i} kind"
        );
    }

    let presets = o["presets"].as_array().unwrap();
    let held = &r.host.presets;
    assert_eq!(held.len(), presets.len(), "{ctx} presets len");
    for (i, p) in presets.iter().enumerate() {
        let p = p.as_array().unwrap();
        assert_eq!(
            held[i].name,
            p[0].as_str().unwrap(),
            "{ctx} preset {i} name"
        );
        assert_eq!(
            held[i].shape,
            p[1].as_str().unwrap(),
            "{ctx} preset {i} shape"
        );
        assert_eq!(
            held[i].mode,
            p[2].as_i64().unwrap() as i32,
            "{ctx} preset {i} mode"
        );
        assert_eq!(
            held[i].scaling_mode,
            p[3].as_i64().unwrap() as i32,
            "{ctx} preset {i} scaling"
        );
    }
    if let Some(file) = o.get("file").and_then(|v| v.as_str())
        && !r.saved_file.is_empty()
    {
        assert_eq!(r.saved_file, file, "{ctx} savedFile");
    }
}

// parity: DrawingCapture.ReplaysTheLegacyProbe
#[test]
fn replays_the_legacy_probe() {
    let observations = read_observations();
    let cases = read_cases();
    let mut by_case: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for o in observations {
        by_case
            .entry(o["case"].as_str().unwrap().to_owned())
            .or_default()
            .push(o);
    }
    assert_eq!(cases.len(), by_case.len());
    for c in &cases {
        assert!(by_case.contains_key(&c.name), "missing {}", c.name);
        let mut r = Replay::new(c);
        assert_eq!(r.host.v.video_rect(), c.video, "{}", c.name);
        let (zoom_move, zoom_scale) = c
            .zoom
            .unwrap_or((PointF::new(0.0, 0.0), PointF::new(1.0, 1.0)));
        assert_eq!(r.host.v.zoom_move(), zoom_move, "{}", c.name);
        assert_eq!(r.host.v.zoom_scale(), zoom_scale, "{}", c.name);
        let mut dump = 0i32;
        for op_line in &c.ops {
            let mut parts = op_line.trim_start().splitn(2, ' ');
            let kind = parts.next().unwrap();
            let rest = parts.next().unwrap_or("");
            if kind != "dump" {
                r.run(kind, rest);
                continue;
            }
            let ctx = format!("{} dump {dump}", c.name);
            compare_dump(
                &r,
                &by_case[&c.name][dump as usize],
                departure_for(&c.name, dump),
                &ctx,
            );
            dump += 1;
        }
        assert_eq!(dump as usize, by_case[&c.name].len(), "{}", c.name);
    }
}

// parity: ShapePresets.LegacyDefaults
#[test]
fn legacy_defaults() {
    let presets = default_shape_presets();
    assert_eq!(presets.len(), 5);
    assert_eq!(
        presets[0],
        ShapePreset {
            name: "rectangle".to_owned(),
            shape: "m 0 0 l 100 0 100 100 0 100".to_owned(),
            mode: 0,
            scaling_mode: 0,
            mark: TierMark::default(),
        }
    );
    assert_eq!(presets[1].name, "circle");
    assert_eq!(presets[1].mode, ShapePreset::BOTH_SCALE_X);
    assert_eq!(presets[2].name, "rounded square 1");
    assert_eq!(presets[3].name, "rounded square 2");
    assert_eq!(presets[4].name, "rounded square 3");
    for p in &presets {
        assert_eq!(p.scaling_mode, ShapePreset::CHANGE_POINTS);
    }
    assert_eq!(write_shape_presets(&presets), default_shape_presets_text());
    let list = shape_list_choices(&presets);
    assert_eq!(list.len(), 7);
    assert_eq!(list[0], "Choose");
    assert_eq!(list[1], "rectangle");
    assert_eq!(list.last().unwrap(), "Edit");
}

// parity: ShapePresets.ReadAndWriteLikeLegacy
#[test]
fn read_and_write_like_legacy() {
    let presets = parse_shape_presets(concat!(
        "Shape: a; m 0 0 l 1 1; 1; 0\n\n",
        "Shape: b;;m 0 0;;2;;1\n",
        "Shape: spaced ;  m 1 1 ;  2 ;  1\n",
        "Shape: c; m 0 0; x; 0\n",
        "Shape: d; m 0 0\n",
        "Not: e; m 0 0; 0; 0\n",
        "Shape: f; m 0 0; 7; 300\n",
        "Shape: g; m 0 0; 1; 0\r\n",
    ));
    assert_eq!(presets.len(), 3);
    assert_eq!(
        presets[0],
        ShapePreset {
            name: "a".to_owned(),
            shape: "m 0 0 l 1 1".to_owned(),
            mode: 1,
            scaling_mode: 0,
            mark: TierMark::default(),
        }
    );
    assert_eq!(
        presets[1],
        ShapePreset {
            name: "b".to_owned(),
            shape: "m 0 0".to_owned(),
            mode: 2,
            scaling_mode: 1,
            mark: TierMark::default(),
        }
    );
    assert_eq!(
        presets[2],
        ShapePreset {
            name: "f".to_owned(),
            shape: "m 0 0".to_owned(),
            mode: 7,
            scaling_mode: 44,
            mark: TierMark::default(),
        }
    );
    assert_eq!(
        write_shape_presets(&presets),
        "Shape: a; m 0 0 l 1 1; 1; 0\nShape: b; m 0 0; 2; 1\nShape: f; m 0 0; 7; 44\n"
    );
    assert!(parse_shape_presets("").is_empty());
}

// parity: ShapesEdition.OpensOnThePresetsIndex
#[test]
fn opens_on_the_presets_index() {
    assert_eq!(
        ShapesEdition::new(default_shape_presets(), 2)
            .current()
            .name,
        "rounded square 1"
    );
    assert_eq!(
        ShapesEdition::new(default_shape_presets(), 5)
            .current()
            .name,
        "rectangle"
    );
    assert_eq!(
        ShapesEdition::new(default_shape_presets(), -1).selection(),
        0
    );
    let empty = ShapesEdition::new(Vec::new(), 0);
    assert!(empty.current().name.is_empty());
    assert!(!empty.can_undo());
}

// parity: ShapesEdition.EachChangeIsKeptAndUndoneInSteps
#[test]
fn each_change_is_kept_and_undone_in_steps() {
    let mut e = ShapesEdition::new(default_shape_presets(), 2);
    assert_eq!(e.set_name("r", None), ShapeNameCheck::Ok);
    assert_eq!(e.set_name("ro", None), ShapeNameCheck::Ok);
    assert_eq!(e.set_name("round", None), ShapeNameCheck::Ok);
    assert_eq!(e.presets()[2].name, "round");
    assert_eq!(e.undo_step(), ShapesStep::Rename as i32);
    e.end_typing();
    assert!(e.set_shape("m 0 0 l 10 0\n10 10"));
    assert_eq!(e.current().shape, "m 0 0 l 10 0 10 10");
    e.set_mode(ShapePreset::ONLY_SCALE_X);
    assert_eq!(e.current().mode, ShapePreset::ONLY_SCALE_X);
    assert_eq!(e.undo_step(), ShapesStep::ChangeScaling as i32);

    assert!(e.undo());
    assert_eq!(e.current().mode, ShapePreset::BOTH_SCALE_X);
    assert_eq!(e.redo_step(), ShapesStep::ChangeScaling as i32);
    assert!(e.undo());
    assert_eq!(e.current().shape, default_shape_presets()[2].shape);
    assert!(e.undo());
    assert_eq!(e.current().name, "rounded square 1");
    assert!(!e.can_undo());
    assert!(e.redo());
    assert_eq!(e.current().name, "round");
    e.set_mode(ShapePreset::SEPARATE_SCALE_XY);
    assert!(!e.can_redo());
    e.select(0);
    assert_eq!(e.set_name("square", None), ShapeNameCheck::Ok);
    assert!(e.undo());
    assert_eq!(e.presets()[0].name, "rectangle");
    assert_eq!(e.presets()[2].name, "round");
}

// parity: ShapesEdition.AValueTheToolCannotUseIsRefusedAndTheLastKept
#[test]
fn a_value_the_tool_cannot_use_is_refused_and_the_last_kept() {
    let mut e = ShapesEdition::new(default_shape_presets(), 1);
    let mut taken = String::new();
    assert_eq!(e.set_name("", None), ShapeNameCheck::Empty);
    assert_eq!(e.set_name("  ", None), ShapeNameCheck::Empty);
    assert_eq!(e.set_name("a;b", None), ShapeNameCheck::Separator);
    assert_eq!(
        e.set_name("RECTANGLE", Some(&mut taken)),
        ShapeNameCheck::Taken
    );
    assert_eq!(taken, "rectangle");
    assert_eq!(e.set_name("Circle", None), ShapeNameCheck::Ok);
    assert!(!e.set_shape(""));
    assert!(!e.set_shape(" \n "));
    assert!(!e.set_shape("m 0 0; l 1 1"));
    assert_eq!(e.current().shape, default_shape_presets()[1].shape);
    e.set_mode(7);
    assert_eq!(e.current().mode, ShapePreset::BOTH_SCALE_X);
    assert_eq!(e.undo_step(), ShapesStep::Rename as i32);
}

// parity: ShapesEdition.NewDuplicateAndDelete
#[test]
fn new_duplicate_and_delete() {
    let mut e = ShapesEdition::new(default_shape_presets(), 0);
    e.add_shape("{\\p1}m 0 0 l 5 5{\\p0}", Tier::Mine);
    assert_eq!(e.selection(), 5);
    assert_eq!(e.current().name, "New shape");
    assert_eq!(e.current().shape, "m 0 0 l 5 5");
    e.add_shape("no drawing", Tier::Mine);
    assert_eq!(e.current().name, "New shape 2");
    assert_eq!(e.current().shape, "m 0 0 l 100 0 100 100 0 100");
    assert_eq!(e.undo_step(), ShapesStep::NewShape as i32);
    e.select(2);
    e.duplicate();
    assert_eq!(e.selection(), 3);
    assert_eq!(e.current().name, "rounded square copy");
    assert_eq!(e.current().shape, e.presets()[2].shape);
    e.select(2);
    e.duplicate();
    assert_eq!(e.current().name, "rounded squar copy 2");
    assert!(e.remove());
    assert_eq!(e.current().name, "rounded square copy");
    assert_eq!(e.undo_step(), ShapesStep::DeleteShape as i32);
    assert!(e.undo());
    assert_eq!(e.current().name, "rounded squar copy 2");
    let mut one = ShapesEdition::new(
        vec![ShapePreset {
            name: "only".to_owned(),
            shape: "m 0 0".to_owned(),
            mode: 0,
            scaling_mode: 0,
            mark: TierMark::default(),
        }],
        0,
    );
    assert!(!one.can_remove());
    assert!(!one.remove());
    assert_eq!(one.presets().len(), 1);
}

// parity: ShapesEdition.ATakenNameIsReplacedInOneStep
#[test]
fn a_taken_name_is_replaced_in_one_step() {
    let mut e = ShapesEdition::new(default_shape_presets(), 3);
    let mut taken = String::new();
    assert_eq!(
        e.set_name("Circle", Some(&mut taken)),
        ShapeNameCheck::Taken
    );
    e.replace_named("Circle");
    assert_eq!(e.presets().len(), 4);
    assert_eq!(e.selection(), 2);
    assert_eq!(e.current().name, "Circle");
    assert_eq!(e.current().shape, default_shape_presets()[3].shape);
    assert_eq!(e.undo_step(), ShapesStep::ReplaceShape as i32);
    assert!(e.undo());
    assert_eq!(e.presets(), default_shape_presets().as_slice());
    assert_eq!(e.selection(), 3);
}

// parity: ShapesEdition.RenamesFollowUndoRedoAndUndoAll
#[test]
fn renames_follow_undo_redo_and_undo_all() {
    let through = |mut name: String, renames: &[Renamed]| -> String {
        for r in renames {
            if name == r.from {
                name = r.to.clone();
            }
        }
        name
    };
    let opened = default_shape_presets();
    let mut e = ShapesEdition::new(opened.clone(), 3);
    e.replace_named("Circle");
    assert_eq!(through(opened[3].name.clone(), e.renamed()), "Circle");
    assert!(e.undo());
    assert_eq!(through("Circle".to_owned(), e.renamed()), opened[3].name);
    assert!(e.redo());
    assert_eq!(through(opened[3].name.clone(), e.renamed()), "Circle");
    assert!(e.set_shape("m 0 0 l 9 9"));
    assert!(e.renamed().is_empty());
    assert!(e.undo_all());
    assert_eq!(through("Circle".to_owned(), e.renamed()), opened[3].name);
    assert!(e.undo());
    e.select(1);
    let before = e.current().name.clone();
    assert_eq!(e.set_name("r", None), ShapeNameCheck::Ok);
    assert_eq!(e.set_name("ring", None), ShapeNameCheck::Ok);
    assert_eq!(through("r".to_owned(), e.renamed()), "ring");
    assert!(e.undo());
    assert_eq!(through("ring".to_owned(), e.renamed()), before);
    assert!(e.remove());
    assert!(e.renamed().is_empty());
    let mut same = ShapesEdition::new(opened.clone(), 3);
    same.replace_named("Circle");
    assert!(same.undo());
    let revision = same.revision();
    same.restore_defaults(opened.clone());
    assert_eq!(same.revision(), revision);
    same.select((opened.len() as i32) - 1);
    assert!(same.remove());
    assert_eq!(same.selection(), (opened.len() as i32) - 2);
}

// parity: ShapesEdition.RedoBringsBackTheStepsOwnSelection
#[test]
fn redo_brings_back_the_steps_own_selection() {
    let mut e = ShapesEdition::new(default_shape_presets(), 2);
    e.duplicate();
    assert_eq!(e.selection(), 3);
    e.select(0);
    assert!(e.undo());
    assert_eq!(e.selection(), 2);
    e.select(4);
    assert!(e.redo());
    assert_eq!(e.selection(), 3);
    assert_eq!(e.current().name, "rounded square copy");
    e.select(1);
    assert!(e.undo());
    assert_eq!(e.selection(), 2);
}

// parity: ShapesEdition.TakeFromTheActiveLineReplacesTheDrawing
#[test]
fn take_from_the_active_line_replaces_the_drawing() {
    let mut e = ShapesEdition::new(default_shape_presets(), 0);
    assert!(!e.take_from_line("no drawing"));
    assert!(!e.can_undo());
    assert!(e.take_from_line("{\\p1}m 0 0 l 1 1{\\p0}x{\\p2}m 5 5 l 6 6"));
    assert_eq!(e.presets().len(), 5);
    assert_eq!(e.current().name, "rectangle");
    assert_eq!(e.current().shape, "m 5 5 l 6 6");
    assert_eq!(e.undo_step(), ShapesStep::TakeFromLine as i32);
}

// parity: ShapesEdition.RestoreDefaultsAndUndoAllAreOneStep
#[test]
fn restore_defaults_and_undo_all_are_one_step() {
    let mut mine = default_shape_presets();
    mine.insert(
        0,
        ShapePreset {
            name: "star".to_owned(),
            shape: "m 0 0 l 1 1".to_owned(),
            mode: 1,
            scaling_mode: 0,
            mark: TierMark::default(),
        },
    );
    let mut e = ShapesEdition::new(mine.clone(), 2);
    e.set_name("ring", None);
    e.end_typing();
    e.select(0);
    e.set_mode(ShapePreset::ONLY_SCALE_X);
    e.select(3);
    e.restore_defaults(default_shape_presets());
    assert_eq!(e.presets(), default_shape_presets().as_slice());
    assert_eq!(e.current().name, "rounded square 1");
    assert_eq!(e.undo_step(), ShapesStep::RestoreDefaults as i32);
    assert!(e.undo());
    assert_eq!(e.presets()[0].name, "star");
    assert!(e.undo_all());
    assert_eq!(e.presets(), mine.as_slice());
    assert_eq!(e.undo_step(), ShapesStep::UndoAll as i32);
    assert!(!e.undo_all());
    assert!(e.undo());
    assert_eq!(e.presets()[2].name, "ring");
    let mut same = ShapesEdition::new(default_shape_presets(), 0);
    same.restore_defaults(default_shape_presets());
    assert!(!same.can_undo());
}

// parity: ShapesEdition.TiersKeepTheirOwnNamesAndTheHiddenOneIsReadOnly
#[test]
fn tiers_keep_their_own_names_and_the_hidden_one_is_read_only() {
    let ours = ShapePreset {
        name: "Star".to_owned(),
        shape: "m 0 0 l 5 5".to_owned(),
        mode: 0,
        scaling_mode: 0,
        mark: TierMark {
            tier: Tier::Project,
            hidden: false,
        },
    };
    let theirs = ShapePreset {
        name: "star".to_owned(),
        shape: "m 0 0 l 1 1".to_owned(),
        mode: 0,
        scaling_mode: 0,
        mark: TierMark {
            tier: Tier::Mine,
            hidden: false,
        },
    };
    let ring = ShapePreset {
        name: "ring".to_owned(),
        shape: "m 0 0 l 2 2".to_owned(),
        mode: 0,
        scaling_mode: 0,
        mark: TierMark {
            tier: Tier::Mine,
            hidden: false,
        },
    };
    let combined = combine_tiers(vec![ours], vec![theirs, ring], same_name_ignoring_case);
    let mut e = ShapesEdition::new(combined, 1);
    assert!(e.read_only());
    e.set_mode(ShapePreset::ONLY_SCALE_X);
    e.replace_named("ring");
    assert!(!e.can_undo());
    e.select(2);
    assert_eq!(e.set_name("STAR", None), ShapeNameCheck::Taken);
    e.select(0);
    assert_eq!(e.set_name("Ring", None), ShapeNameCheck::Ok);
    assert!(!e.presets()[1].mark.hidden);
    assert!(e.presets()[2].mark.hidden);
    e.add_shape("", Tier::Project);
    assert_eq!(e.selection(), 1);
    assert_eq!(e.current().mark.tier, Tier::Project);
    assert_eq!(e.current().name, "New shape");
    e.add_shape("", Tier::Mine);
    assert_eq!(e.current().mark.tier, Tier::Mine);
    assert_eq!(e.current().name, "New shape");
    assert!(e.current().mark.hidden);
}

// parity: ShapesEdition.CopyAndMoveCrossTiersInOneStepEach
#[test]
fn copy_and_move_cross_tiers_in_one_step_each() {
    let ours = ShapePreset {
        name: "star".to_owned(),
        shape: "m 0 0 l 5 5".to_owned(),
        mode: 0,
        scaling_mode: 0,
        mark: TierMark {
            tier: Tier::Project,
            hidden: false,
        },
    };
    let theirs = ShapePreset {
        name: "Star".to_owned(),
        shape: "m 0 0 l 1 1".to_owned(),
        mode: 0,
        scaling_mode: 0,
        mark: TierMark {
            tier: Tier::Mine,
            hidden: true,
        },
    };
    let ring = ShapePreset {
        name: "ring".to_owned(),
        shape: "m 0 0 l 2 2".to_owned(),
        mode: 0,
        scaling_mode: 0,
        mark: TierMark {
            tier: Tier::Mine,
            hidden: false,
        },
    };
    let mut e = ShapesEdition::new(vec![ours, theirs, ring], 2);
    assert!(e.tier_clash().is_none());
    assert!(e.send_to_other_tier(false, &ClashChoice::default(), ""));
    assert_eq!(e.undo_step(), ShapesStep::CopyToTier as i32);
    assert_eq!(e.presets().len(), 4);
    assert_eq!(e.current().mark.tier, Tier::Project);
    assert_eq!(e.current().name, "ring");
    assert!(e.presets()[3].mark.hidden);
    e.select(2);
    assert_eq!(e.tier_clash().as_deref(), Some("star"));
    assert!(!e.send_to_other_tier(
        true,
        &ClashChoice {
            action: ClashAction::Skip,
            new_name: String::new(),
        },
        ""
    ));
    assert!(e.send_to_other_tier(
        true,
        &ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        },
        "star"
    ));
    assert_eq!(e.undo_step(), ShapesStep::MoveToTier as i32);
    assert_eq!(e.current().name, "star (2)");
    assert_eq!(e.current().mark.tier, Tier::Project);
    assert_eq!(items_in(e.presets(), Tier::Mine).len(), 1);
    e.restore_defaults(default_shape_presets());
    assert_eq!(items_in(e.presets(), Tier::Project).len(), 3);
    assert_eq!(
        items_in(e.presets(), Tier::Mine).len(),
        default_shape_presets().len()
    );
}

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
    "[Events]\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(150,150)\\p1}m 0 0 l 300 0 300 300\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(300,300)}\n",
);

fn set_up(host: &mut TestHost, reference: bool) {
    let mut s = DocumentSession::new(load(SCRIPT), reference);
    let id = ids(&s)[0];
    let mut sel = BTreeSet::new();
    sel.insert(id);
    s.set_selection(Selection {
        active: Some(id),
        selected: sel,
        anchor: Some(id),
        extent: None,
    });
    host.s = Some(Box::new(s));
    host.v.set_client(640, 360, 0);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 0,
        sar_den: 1,
    });
}

fn at(kind: PointerKind, x: i32, y: i32, left: bool, b: PointerButton) -> Pointer {
    Pointer {
        kind,
        x,
        y,
        left_down: left,
        button: b,
        ..Pointer::default()
    }
}

// parity: DrawingGesture.ADragIsOneStepAndEscRestores
#[test]
fn a_drag_is_one_step_and_esc_restores() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = DrawingTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    let id = ids(host.s.as_ref().unwrap())[0];
    let steps = host.s.as_ref().unwrap().history_size();
    tool.pointer(
        &at(PointerKind::Press, 150, 50, true, PointerButton::Left),
        &mut host,
    );
    for i in 1..=10 {
        tool.pointer(
            &at(
                PointerKind::Move,
                150 + i,
                50 + i,
                true,
                PointerButton::None,
            ),
            &mut host,
        );
    }
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\an7\\pos(150,150)\\p1}m 0 0 l 300 0 300 300"
    );
    assert_eq!(
        host.g.as_ref().unwrap().staged(id, false),
        Some(&b"{\\an7\\pos(150,150)\\p1}m 0 0 l 330 30 300 300{\\p0}"[..])
    );
    tool.pointer(
        &at(PointerKind::Release, 160, 60, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\an7\\pos(150,150)\\p1}m 0 0 l 330 30 300 300{\\p0}"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(
        host.s
            .as_ref()
            .unwrap()
            .history_steps()
            .last()
            .unwrap()
            .name,
        b"Visual vector drawing tool"
    );
    tool.pointer(
        &at(PointerKind::Press, 160, 60, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 200, 100, true, PointerButton::None),
        &mut host,
    );
    assert!(host.g.is_some());
    host.cancel_with_tool(&mut tool);
    tool.pointer(
        &at(PointerKind::Move, 210, 110, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 210, 110, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\an7\\pos(150,150)\\p1}m 0 0 l 330 30 300 300{\\p0}"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(tool.editor().points[1].x, 330.0);
}

// parity: DrawingGesture.AShapeDragIsOneStepAndAProtectedSessionRefusesIt
#[test]
fn a_shape_drag_is_one_step_and_a_protected_session_refuses_it() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = DrawingTool::new();
    let all = ids(host.s.as_ref().unwrap());
    let mut sel = BTreeSet::new();
    sel.insert(all[1]);
    host.s.as_mut().unwrap().set_selection(Selection {
        active: Some(all[1]),
        selected: sel,
        anchor: Some(all[1]),
        extent: None,
    });
    tool.reset(&mut host);
    assert!(tool.set_option("shape", 1, &mut host));
    assert_eq!(tool.shape(), 0);
    let steps = host.s.as_ref().unwrap().history_size();
    tool.pointer(
        &at(PointerKind::Press, 100, 100, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 200, 150, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 200, 150, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), all[1]).text,
        b"{\\p1\\an7\\pos(300,300)}m 1 1 l 301 1 301 151 1 151{\\p0}"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    let o = tool.overlay(&host);
    assert_eq!(o.lines.len(), 4);
    assert_eq!(o.lines[0].from, PointF::new(100.0, 100.0));
    assert_eq!(o.lines[1].from, PointF::new(200.0, 100.0));
    assert_eq!(o.lines[2].from, PointF::new(200.0, 150.0));
    assert_eq!(o.lines[0].argb, 0xFFBB_0000);
    tool.pointer(
        &at(PointerKind::Press, 400, 300, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 400, 320, true, PointerButton::None),
        &mut host,
    );
    assert!(host.g.is_some());
    tool.pointer(
        &at(PointerKind::Release, 400, 320, false, PointerButton::Left),
        &mut host,
    );
    assert!(host.g.is_none());
    assert!(!tool.rectangle_visible());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);

    let mut ref_host = TestHost::default();
    set_up(&mut ref_host, true);
    let mut ref_tool = DrawingTool::new();
    ref_tool.reset(&mut ref_host);
    ref_tool.set_option("shape", 1, &mut ref_host);
    let ref_steps = ref_host.s.as_ref().unwrap().history_size();
    ref_tool.pointer(
        &at(PointerKind::Press, 100, 100, true, PointerButton::Left),
        &mut ref_host,
    );
    ref_tool.pointer(
        &at(PointerKind::Move, 200, 150, true, PointerButton::None),
        &mut ref_host,
    );
    ref_tool.pointer(
        &at(PointerKind::Release, 200, 150, false, PointerButton::Left),
        &mut ref_host,
    );
    assert_eq!(ref_host.s.as_ref().unwrap().history_size(), ref_steps);
    assert!(ref_host.g.is_none());
}

// parity: DrawingOptions.SevenModesAndTheShapeList
#[test]
fn seven_modes_and_the_shape_list() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = DrawingTool::new();
    tool.reset(&mut host);
    let mut options = tool.options(&host);
    assert_eq!(options.len(), 11);
    assert_eq!(options[8].name, "pathfinder");
    assert_eq!(options[9].name, "join");
    assert_eq!(options[10].name, "offset");
    let roles = [
        "vector-drag",
        "vector-line",
        "vector-bezier",
        "vector-bspline",
        "vector-freehand",
        "vector-point",
        "vector-delete",
    ];
    for i in 0..7 {
        assert_eq!(options[i].icon_role, roles[i]);
        assert!(options[i].enabled);
        assert_eq!(options[i].checked, i == 1);
    }
    assert_eq!(options[7].kind, ToolOptionKind::Choice);
    assert_eq!(options[7].icon_role, "shape-presets");
    assert_eq!(options[7].choices.len(), 7);
    assert_eq!(options[7].index, 0);
    assert!(tool.set_option("shape", 2, &mut host));
    options = tool.options(&host);
    assert_eq!(options.len(), 8);
    for opt in options.iter().take(7) {
        assert!(!opt.enabled);
        assert!(!opt.checked);
    }
    assert_eq!(options[7].index, 2);
    assert!(!tool.set_option("mode0", 1, &mut host));
    assert!(!tool.set_option("freehand", 1, &mut host));
    tool.set_option("shape", 0, &mut host);
    tool.editor_mut().mode = 0;
    let wheel = Pointer {
        kind: PointerKind::Wheel,
        wheel_steps: 1,
        ..Pointer::default()
    };
    tool.pointer(&wheel, &mut host);
    assert_eq!(tool.editor().mode, 5);
}

// parity: DrawingOptions.ChangedPresetsAreReadAgain
#[test]
fn changed_presets_are_read_again() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = DrawingTool::new();
    tool.reset(&mut host);
    assert!(tool.set_option("shape", 1, &mut host));
    let rectangle = tool.shape_points().len();
    assert_ne!(rectangle, 3);
    host.presets[0].shape = "m 0 0 l 100 0 0 100".to_owned();
    tool.set_option("shape", 1, &mut host);
    assert_eq!(tool.shape_points().len(), rectangle);
    let changes = host.changes;
    tool.presets_changed(1, &mut host, true);
    assert_eq!(tool.shape(), 0);
    assert_eq!(tool.shape_selection(), 1);
    assert_eq!(tool.shape_points().len(), 3);
    assert_eq!(host.changes, changes + 1);
    tool.set_option("shape", 0, &mut host);
    tool.presets_changed(0, &mut host, true);
    assert_eq!(tool.shape(), -1);
    assert!(tool.set_option("shape", 1, &mut host));
    host.presets[0].shape = "m 0 0 l 100 0 100 100 0 100 0 50".to_owned();
    let hidden = host.changes;
    tool.presets_changed(1, &mut host, false);
    assert_eq!(tool.shape_points().len(), 5);
    assert_eq!(host.changes, hidden);
}

// parity: DrawingTool.MoveFollowsTheVideosTime
#[test]
fn move_follows_the_videos_time() {
    let mut host = TestHost::default();
    let mut s = DocumentSession::new(
        load(concat!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[Events]\n",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\move(300,300,900,600)\\p1}m 0 0 l 100 0\n",
        )),
        false,
    );
    let id = ids(&s)[0];
    let mut sel = BTreeSet::new();
    sel.insert(id);
    s.set_selection(Selection {
        active: Some(id),
        selected: sel,
        anchor: Some(id),
        extent: None,
    });
    host.s = Some(Box::new(s));
    host.v.set_client(640, 360, 0);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 0,
        sar_den: 1,
    });
    let mut tool = DrawingTool::new();
    host.time_ms = 1000;
    tool.reset(&mut host);
    assert_eq!(tool.position(), PointF::new(300.0, 300.0));
    host.time_ms = 1500;
    let _ = tool.overlay(&host);
    assert_eq!(tool.position(), PointF::new(600.0, 450.0));
    host.time_ms = 2500;
    let _ = tool.overlay(&host);
    assert_eq!(tool.position(), PointF::new(900.0, 600.0));
}

// parity: DrawingDeparture.ChangingScaleKeepsTheDrawingInPlace
#[test]
fn changing_scale_keeps_the_drawing_in_place() {
    let mut host = TestHost::default();
    let mut s = DocumentSession::new(
        load(concat!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[Events]\n",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(300,300)}Text\n",
        )),
        false,
    );
    let id = ids(&s)[0];
    let mut sel = BTreeSet::new();
    sel.insert(id);
    s.set_selection(Selection {
        active: Some(id),
        selected: sel,
        anchor: Some(id),
        extent: None,
    });
    host.s = Some(Box::new(s));
    host.v.set_client(640, 360, 0);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 0,
        sar_den: 1,
    });
    host.set_shapes_file("Shape: scaled; m 0 0 l 100 0 100 100 0 100; 0; 1\n");
    let mut tool = DrawingTool::new();
    tool.reset(&mut host);
    assert!(tool.set_option("shape", 1, &mut host));
    let steps = host.s.as_ref().unwrap().history_size();
    tool.pointer(
        &at(PointerKind::Press, 100, 100, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 150, 140, true, PointerButton::None),
        &mut host,
    );
    assert_eq!(
        host.g.as_ref().unwrap().staged(id, false),
        Some(
            &b"{\\fscy120\\fscx150\\p1\\an7\\pos(300,300)}m 1 1 l 151 1 151 121 1 121{\\p0}{Text}"
                [..]
        )
    );
    tool.pointer(
        &at(PointerKind::Move, 200, 160, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 200, 160, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\fscy120\\fscx150\\p1\\an7\\pos(300,300)}m 1 1 l 301 1 301 181 1 181{\\p0}{Text}"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
}

// parity: DrawingPointer.TheShapesRectangleEdgesAndCornersShowTheirResizeShapes
#[test]
fn the_shapes_rectangle_edges_and_corners_show_their_resize_shapes() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = DrawingTool::new();
    let rows = ids(host.s.as_ref().unwrap());
    let mut sel = BTreeSet::new();
    sel.insert(rows[1]);
    host.s.as_mut().unwrap().set_selection(Selection {
        active: Some(rows[1]),
        selected: sel,
        anchor: Some(rows[1]),
        extent: None,
    });
    tool.reset(&mut host);
    assert!(tool.set_option("shape", 1, &mut host));
    tool.pointer(
        &at(PointerKind::Move, 100, 100, false, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    tool.pointer(
        &at(PointerKind::Press, 100, 100, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 200, 150, true, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    tool.pointer(
        &at(PointerKind::Release, 200, 150, false, PointerButton::Left),
        &mut host,
    );
    assert!(tool.rectangle_visible());
    assert_eq!(host.pointer_shape(), PointerShape::SizeNWSE);
    let hovers = [
        (100, 125, PointerShape::SizeWE),
        (200, 125, PointerShape::SizeWE),
        (150, 100, PointerShape::SizeNS),
        (150, 150, PointerShape::SizeNS),
        (100, 100, PointerShape::SizeNWSE),
        (200, 150, PointerShape::SizeNWSE),
        (200, 100, PointerShape::SizeNESW),
        (100, 150, PointerShape::SizeNESW),
        (150, 125, PointerShape::Arrow),
        (400, 300, PointerShape::Arrow),
    ];
    for (x, y, shape) in hovers {
        tool.pointer(
            &at(PointerKind::Move, x, y, false, PointerButton::None),
            &mut host,
        );
        assert_eq!(host.pointer_shape(), shape, "{x},{y}");
        tool.pointer(
            &at(PointerKind::Move, 150, 125, false, PointerButton::None),
            &mut host,
        );
        assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    }
    tool.pointer(
        &at(PointerKind::Move, 200, 125, false, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Press, 200, 125, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 260, 40, true, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::SizeWE);
    tool.pointer(
        &at(PointerKind::Release, 260, 40, false, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 150, 125, false, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: DrawingPointer.TheDrawingsPointsSetNoShape
#[test]
fn the_drawings_points_set_no_shape() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = DrawingTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    tool.pointer(
        &at(PointerKind::Move, 150, 50, false, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Press, 150, 50, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 160, 60, true, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    tool.pointer(
        &at(PointerKind::Release, 160, 60, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

const SHAPES_SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[Events]\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(0,0)\\p1\\clip(m 50 0 l 150 0 150 100 50 100)}m 0 0 l 100 0 100 100 0 100\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(0,0)\\p1}m 0 0 l 100 0 100 100 0 100\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(50,0)\\p1}m 0 0 l 100 0 100 100 0 100\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(0,0)\\p1\\clip(m 500 500 l 600 500 600 600)}m 0 0 l 100 0 100 100 0 100\n",
);

fn set_up_shapes(host: &mut TestHost, active: usize) {
    let mut s = DocumentSession::new(load(SHAPES_SCRIPT), false);
    let id = ids(&s)[active];
    let mut sel = BTreeSet::new();
    sel.insert(id);
    s.set_selection(Selection {
        active: Some(id),
        selected: sel,
        anchor: Some(id),
        extent: None,
    });
    host.s = Some(Box::new(s));
    host.v.set_client(640, 360, 0);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 0,
        sar_den: 1,
    });
}

fn drawing_of(text: &[u8]) -> Vec<Vec<Point>> {
    let s = std::str::from_utf8(text).unwrap();
    let start = s.find("\\p1").unwrap();
    let open = start + s[start..].find('}').unwrap();
    let after = &s[open + 1..];
    let body = match after.find('{') {
        Some(close) => &after[..close],
        None => after,
    };
    read_drawing(body.as_bytes(), 0.25)
}

fn area(contours: &[Vec<Point>]) -> f64 {
    let mut a = 0.0;
    for c in contours {
        for i in 0..c.len() {
            let next = (i + 1) % c.len();
            a += c[i].x * c[next].y - c[next].x * c[i].y;
        }
    }
    a.abs() / 2.0
}

fn option_named(options: &[ToolOption], name: &str) -> Option<ToolOption> {
    options.iter().find(|o| o.name == name).cloned()
}

// parity: DrawingPathfinder.CombinesWithTheClipInOneStepAndDropsIt
#[test]
fn combines_with_the_clip_in_one_step_and_drops_it() {
    let mut host = TestHost::default();
    set_up_shapes(&mut host, 0);
    let mut tool = DrawingTool::new();
    tool.reset(&mut host);
    let id = ids(host.s.as_ref().unwrap())[0];
    let pf = option_named(&tool.options(&host), "pathfinder").unwrap();
    assert!(pf.enabled);
    assert_eq!(pf.choices.len(), 4);
    assert_eq!(pf.choice_roles[3], "shape-exclude");

    tool.preview_option("pathfinder", 0, &mut host);
    assert!((area(tool.preview()) - 15000.0).abs() <= 1.0);
    assert!(!tool.overlay(&host).polygons.is_empty());
    tool.preview_option("pathfinder", -1, &mut host);
    assert!(tool.preview().is_empty());

    let steps = host.s.as_ref().unwrap().history_size();
    assert!(tool.set_option("pathfinder", 2, &mut host));
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    let text = line(host.s.as_ref().unwrap(), id).text;
    let text_str = std::str::from_utf8(&text).unwrap();
    assert!(!text_str.contains("\\clip"), "{text_str}");
    assert!(
        (area(&drawing_of(&text)) - 5000.0).abs() <= 1.0,
        "{text_str}"
    );
    assert!(host.s.as_mut().unwrap().undo());
    let undone = line(host.s.as_ref().unwrap(), id).text;
    assert!(std::str::from_utf8(&undone).unwrap().contains("\\clip"));
}

// parity: DrawingPathfinder.CombinesThePickedLinesIntoTheActiveOne
#[test]
fn combines_the_picked_lines_into_the_active_one() {
    let mut host = TestHost::default();
    set_up_shapes(&mut host, 1);
    let mut tool = DrawingTool::new();
    let all = ids(host.s.as_ref().unwrap());
    host.picker.pick(vec![all[1], all[2]]);
    tool.reset(&mut host);
    let other = line(host.s.as_ref().unwrap(), all[2]).text;
    assert!(tool.set_option("pathfinder", 1, &mut host));
    assert!(
        (area(&drawing_of(&line(host.s.as_ref().unwrap(), all[1]).text)) - 5000.0).abs() <= 1.0
    );
    assert_eq!(line(host.s.as_ref().unwrap(), all[2]).text, other);
}

// parity: DrawingPathfinder.IsOffWithoutASecondShapeAndRefusesAnEmptyResult
#[test]
fn is_off_without_a_second_shape_and_refuses_an_empty_result() {
    let mut host = TestHost::default();
    set_up_shapes(&mut host, 1);
    let mut tool = DrawingTool::new();
    tool.reset(&mut host);
    assert!(
        !option_named(&tool.options(&host), "pathfinder")
            .unwrap()
            .enabled
    );
    assert!(!tool.set_option("pathfinder", 0, &mut host));

    let mut apart = TestHost::default();
    set_up_shapes(&mut apart, 3);
    let mut second = DrawingTool::new();
    second.reset(&mut apart);
    let id = ids(apart.s.as_ref().unwrap())[3];
    let before = line(apart.s.as_ref().unwrap(), id).text;
    assert!(!second.set_option("pathfinder", 2, &mut apart));
    assert_eq!(apart.bells, 1);
    assert_eq!(apart.notices.len(), 1);
    assert_eq!(line(apart.s.as_ref().unwrap(), id).text, before);
}

// parity: DrawingOffset.PreviewsTheWidthAndAppliesItInOneStep
#[test]
fn previews_the_width_and_applies_it_in_one_step() {
    let mut host = TestHost::default();
    set_up_shapes(&mut host, 1);
    let mut tool = DrawingTool::new();
    tool.reset(&mut host);
    let id = ids(host.s.as_ref().unwrap())[1];
    assert!(
        !option_named(&tool.options(&host), "offset")
            .unwrap()
            .enabled
    );
    assert!(tool.set_value("offset", "10", &mut host, ValueEdit::Commit));
    assert!(tool.set_option("join", 0, &mut host));
    assert_eq!(tool.offset_join(), JoinType::Miter);
    assert!((area(tool.preview()) - 14400.0).abs() <= 1.0);
    assert!(
        option_named(&tool.options(&host), "offset")
            .unwrap()
            .enabled
    );
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(tool.set_option("offset", 1, &mut host));
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert!((area(&drawing_of(&line(host.s.as_ref().unwrap(), id).text)) - 14400.0).abs() <= 1.0);
    assert_eq!(tool.offset_width(), 0.0);
    assert!(tool.preview().is_empty());
    assert!(tool.set_value("offset", "-20", &mut host, ValueEdit::Commit));
    assert!((area(tool.preview()) - 6400.0).abs() <= 1.0);
}
