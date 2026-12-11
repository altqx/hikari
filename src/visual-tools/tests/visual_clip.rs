use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection};
use hikari_subtitle::{Document, Line, LineId, SharedLine};
use hikari_visual_tools::clip;
use hikari_visual_tools::vector::legacy;
use hikari_visual_tools::{
    BatchPicker, Family, Gesture, IntRect, Key, Overlay, PointF, Pointer, PointerButton,
    PointerKind, PointerShape, RectangleClipTool, SourceGeometry, ToolNotice, ToolOptionKind,
    VectorClipTool, VectorEditor, VectorPoint, VideoView, VisualHost, VisualTool, keys,
    make_visual_tool, parse_vector_points, serialize_vector_points,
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

fn legacy_clip_places_raw(text: &str) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    while let Some(rel_clip) = text[at..].find("clip(") {
        let clip_pos = at + rel_clip;
        let Some(rel_close) = text[clip_pos..].find(')') else {
            break;
        };
        let close = clip_pos + rel_close;
        let open = clip_pos + 5;
        out.push_str(&text[at..open]);
        let body = &text[open..close];
        if !body.contains('m') {
            out.push_str(body);
        } else {
            let bytes = body.as_bytes();
            let mut token = 0usize;
            while token <= bytes.len() {
                let mut end = token;
                while end < bytes.len() && bytes[end] != b' ' && bytes[end] != b',' {
                    end += 1;
                }
                let word = &body[token..end];
                let scale_prefix = end < bytes.len() && bytes[end] == b',';
                let parsed = if !word.is_empty() && !scale_prefix {
                    word.parse::<f64>().ok()
                } else {
                    None
                };
                if let Some(v) = parsed {
                    out.push_str(&legacy::getfloat(v as f32, "6.0f"));
                } else {
                    out.push_str(word);
                }
                if end < bytes.len() {
                    out.push(bytes[end] as char);
                }
                token = end + 1;
            }
        }
        at = close;
    }
    out.push_str(&text[at..]);
    out
}

fn legacy_clip_places(actual: &str, legacy_str: &str) -> String {
    if actual == legacy_str {
        actual.to_owned()
    } else {
        legacy_clip_places_raw(actual)
    }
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
    handles: f32,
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
            handles: 1.0,
            pointer_shape: PointerShape::Arrow,
        }
    }
}

impl TestHost {
    fn cancel_with_tool(&mut self, tool: &mut dyn VisualTool) {
        self.g = None;
        tool.reset(self);
    }
}

impl VisualHost for TestHost {
    fn view(&self) -> &VideoView {
        &self.v
    }

    fn handle_scale(&self) -> f32 {
        self.handles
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

    fn pointer_shape(&self) -> PointerShape {
        self.pointer_shape
    }

    fn set_pointer_shape(&mut self, shape: PointerShape) {
        self.pointer_shape = shape;
    }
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
    lines: Vec<(String, Option<String>)>,
    select: Vec<usize>,
    rect: bool,
    mode: i32,
    ops: Vec<String>,
}

fn read_cases() -> Vec<Case> {
    let path = repo_root().join("tests/fixtures/legacy-cases/inputs/clip-cases.txt");
    let content = std::fs::read_to_string(&path).unwrap();
    let mut out = Vec::new();
    let mut c = Case {
        rect: true,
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
                    rect: true,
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
                c.lines.push((rest.to_owned(), None));
            }
            "tl" => {
                c.lines.last_mut().unwrap().1 = Some(rest.to_owned());
            }
            "select" => {
                c.select = rest
                    .split_whitespace()
                    .map(|t| t.parse().unwrap())
                    .collect();
            }
            "tool" => {
                c.rect = rest.trim() == "rect";
                tool_seen = true;
            }
            "mode" if !tool_seen => {
                c.mode = rest.trim().parse().unwrap();
            }
            "end" => {
                out.push(std::mem::take(&mut c));
            }
            "caret" => {}
            _ => {
                c.ops.push(line.to_owned());
            }
        }
    }
    out
}

fn read_observations() -> Vec<Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-t4-clip-20261005/observations.jsonl");
    let content = std::fs::read_to_string(&path).unwrap();
    content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Departure {
    ReadFromStart,
    ZeroRectangle,
    WheelInvertSlot,
}

fn departure_for(case_name: &str, dump: i32) -> Option<Departure> {
    match (case_name, dump) {
        ("rect-second-block-caret", 0) => Some(Departure::ReadFromStart),
        ("rect-zero-width", 0) => Some(Departure::ZeroRectangle),
        ("vector-wheel-to-invert", 1) => Some(Departure::WheelInvertSlot),
        _ => None,
    }
}

fn history_name(legacy: &str) -> &'static str {
    if legacy == "VISUAL_RECT_CLIP" {
        "Visual rectangular clipping tool"
    } else {
        "Visual vector clipping tool"
    }
}

struct Replay<'a> {
    c: &'a Case,
    host: TestHost,
    rect: RectangleClipTool,
    vector: VectorClipTool,
    line_ids: Vec<LineId>,
    history_start: usize,
    pending_mode: i32,
}

impl<'a> Replay<'a> {
    fn new(c: &'a Case) -> Self {
        let mut script = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: {}\nPlayResY: {}\n",
            c.script_w, c.script_h
        );
        if c.lines.iter().any(|l| l.1.is_some()) {
            script.push_str("TLMode: Yes\n");
        }
        script.push_str("\n[Events]\n");
        for l in &c.lines {
            script.push_str("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,");
            script.push_str(&l.0);
            script.push('\n');
        }
        let mut document = load(&script);
        let all: Vec<LineId> = document.lines().map(|l| l.id).collect();
        for (i, l) in c.lines.iter().enumerate() {
            let mut rec = (**document.line(all[i]).unwrap()).clone();
            rec.text = l.0.as_bytes().to_vec();
            if let Some(tl) = &l.1 {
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
        Self {
            c,
            host,
            rect: RectangleClipTool::new(),
            vector: VectorClipTool::new(),
            line_ids,
            history_start,
            pending_mode: c.mode,
        }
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
            if self.c.rect {
                self.rect.pointer(&p, &mut self.host);
            } else {
                self.vector.pointer(&p, &mut self.host);
            }
        };
        match op {
            "setvisual" => {
                self.vector.editor_mut().mode = self.pending_mode;
                if self.c.rect {
                    self.rect.reset(&mut self.host);
                } else {
                    self.vector.reset(&mut self.host);
                }
            }
            "mode" => {
                self.pending_mode = rest.trim().parse().unwrap();
            }
            "down" => pointer(PointerKind::Press, PointerButton::Left),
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
                if self.c.rect {
                    self.rect.pointer(&p, &mut self.host);
                } else {
                    self.vector.pointer(&p, &mut self.host);
                }
            }
            "key" => {
                let toks: Vec<&str> = rest.split_whitespace().collect();
                let k = toks[0];
                let flags = toks[1..].join(" ");
                let family = if self.c.rect {
                    Family::RectangleClip
                } else {
                    Family::VectorClip
                };
                let mut key = legacy_key(
                    k,
                    flags.contains("shift"),
                    flags.contains("ctrl"),
                    flags.contains("alt"),
                    family,
                );
                if self.c.rect {
                    self.rect.key(&key, &mut self.host);
                    key.release = true;
                    self.rect.key(&key, &mut self.host);
                } else {
                    self.vector.key(&key, &mut self.host);
                    key.release = true;
                    self.vector.key(&key, &mut self.host);
                }
            }
            "invert" => {
                if self.c.rect {
                    self.rect.set_option("invert", 1, &mut self.host);
                } else {
                    self.vector.set_option("invert", 1, &mut self.host);
                }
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
                if self.c.rect {
                    self.rect.reset(&mut self.host);
                } else {
                    self.vector.reset(&mut self.host);
                }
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

fn compare_dump(r: &Replay<'_>, o: &Value, departure: Option<Departure>, ctx: &str) {
    let s = r.host.s.as_ref().unwrap();
    let multi = r.host.g.as_ref().is_some_and(|g| g.targets().len() > 1);
    let texts = o["texts"].as_array().unwrap();
    for (i, pair) in texts.iter().enumerate() {
        let l = line(s, r.line_ids[i]);
        let l_text = String::from_utf8_lossy(&l.text);
        let exp_text = pair[0].as_str().unwrap();
        assert_eq!(
            legacy_clip_places(&l_text, exp_text),
            exp_text,
            "{ctx} line {i}"
        );
        assert_eq!(
            String::from_utf8_lossy(&l.translation),
            pair[1].as_str().unwrap(),
            "{ctx} line {i} tl"
        );
    }
    if !multi && departure != Some(Departure::ZeroRectangle) {
        let exp_ed = o["editor"].as_str().unwrap();
        assert_eq!(
            legacy_clip_places(&r.editor_text(), exp_ed),
            exp_ed,
            "{ctx} editor"
        );
    }
    if departure != Some(Departure::WheelInvertSlot) {
        assert_eq!(
            r.steps(),
            o["steps"].as_i64().unwrap() as i32,
            "{ctx} steps"
        );
        let history = o["history"].as_array().unwrap();
        if r.steps() > 0 && !history.is_empty() {
            let last_name =
                String::from_utf8_lossy(&s.history_steps().last().unwrap().name).into_owned();
            assert_eq!(
                last_name,
                history_name(history.last().unwrap().as_str().unwrap()),
                "{ctx} history"
            );
        }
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
    if r.c.rect {
        let corners = o["corners"].as_array().unwrap();
        if departure != Some(Departure::ReadFromStart)
            && departure != Some(Departure::ZeroRectangle)
        {
            assert_eq!(
                r.rect.corner(0).x,
                corners[0].as_f64().unwrap() as f32,
                "{ctx}"
            );
            assert_eq!(
                r.rect.corner(0).y,
                corners[1].as_f64().unwrap() as f32,
                "{ctx}"
            );
            assert_eq!(
                r.rect.corner(1).x,
                corners[2].as_f64().unwrap() as f32,
                "{ctx}"
            );
            assert_eq!(
                r.rect.corner(1).y,
                corners[3].as_f64().unwrap() as f32,
                "{ctx}"
            );
            assert_eq!(r.rect.shown(), o["show"].as_bool().unwrap(), "{ctx}");
        }
        assert_eq!(r.rect.inverse(), o["inverse"].as_bool().unwrap(), "{ctx}");
        return;
    }
    let e = r.vector.editor();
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
    let visual = format!("clip({})", o["visual"].as_str().unwrap());
    let actual_visual = format!("clip({})", r.vector.body());
    assert_eq!(
        legacy_clip_places(&actual_visual, &visual),
        visual,
        "{ctx} visual"
    );
    assert_eq!(
        r.vector.vector_scale(),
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
    let frame = r.vector.frame(&r.host);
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
    let mask = o["mask"].as_str().unwrap();
    let lines = r.vector.preview_lines(&r.host);
    if mask.is_empty() {
        assert!(lines.is_empty(), "{ctx} mask empty");
    } else {
        assert_eq!(lines.len(), 1, "{ctx} mask len");
        let chopped = &mask[..mask.len() - 2];
        let (layer_str, mask_text) = chopped.split_once('|').unwrap();
        assert_eq!(
            lines[0].layer.value,
            layer_str.parse::<i64>().unwrap(),
            "{ctx} mask layer"
        );
        let actual_mask = String::from_utf8_lossy(&lines[0].text);
        assert_eq!(
            legacy_clip_places(&actual_mask, mask_text),
            mask_text,
            "{ctx} mask text"
        );
    }
}

// parity: ClipCapture.ReplaysTheLegacyProbe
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
    let mut departures_seen = BTreeSet::new();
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
            let dep = departure_for(&c.name, dump);
            if dep.is_some() {
                departures_seen.insert((c.name.clone(), dump));
            }
            let obs = &by_case[&c.name][dump as usize];
            compare_dump(&r, obs, dep, &ctx);
            match dep {
                Some(Departure::ReadFromStart) => {
                    assert!(!r.rect.shown(), "{ctx}");
                }
                Some(Departure::ZeroRectangle) => {
                    assert!(r.host.g.is_none(), "{ctx}");
                    assert_eq!(r.editor_text(), "{\\b1}Text", "{ctx}");
                    assert_eq!(
                        obs["editor"].as_str().unwrap(),
                        "{\\clip(300,300,300,450)\\b1}Text",
                        "{ctx}"
                    );
                }
                Some(Departure::WheelInvertSlot) => {
                    assert!(obs["recursion"].as_bool().unwrap(), "{ctx}");
                    assert_eq!(r.steps(), 0, "{ctx}");
                }
                None => {}
            }
            dump += 1;
        }
        assert_eq!(dump as usize, by_case[&c.name].len(), "{}", c.name);
    }
    assert_eq!(departures_seen.len(), 3);
}

// parity: VectorPoints.ParseLikeGetVectorPoints
#[test]
fn parse_like_get_vector_points() {
    let pts =
        parse_vector_points("m 0 0 l 10 x 5 b 1 2 3 4 5 6 s 7 8 9 10 11 12 p 13 14 c l 15 16");
    let expected = vec![
        VectorPoint {
            x: 0.0,
            y: 0.0,
            kind: 'm',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 5.0,
            y: 1.0,
            kind: 'b',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 2.0,
            y: 3.0,
            kind: 'b',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 4.0,
            y: 5.0,
            kind: 'b',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 6.0,
            y: 7.0,
            kind: 's',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 8.0,
            y: 9.0,
            kind: 's',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 10.0,
            y: 11.0,
            kind: 's',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 12.0,
            y: 13.0,
            kind: 's',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 14.0,
            y: 15.0,
            kind: 'l',
            start: true,
            selected: false,
        },
    ];
    assert_eq!(pts, expected);
}

// parity: VectorPoints.SerializeLikeGetVisual
#[test]
fn serialize_like_get_visual() {
    let pts = vec![
        VectorPoint {
            x: 0.5,
            y: -0.4,
            kind: 'm',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 100.5,
            y: 0.0,
            kind: 'l',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 101.5,
            y: 2.0,
            kind: 'l',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 1.0,
            y: 1.0,
            kind: 'b',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 2.0,
            y: 2.0,
            kind: 'b',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 3.0,
            y: 3.0,
            kind: 'b',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 4.0,
            y: 4.0,
            kind: 's',
            start: true,
            selected: false,
        },
        VectorPoint {
            x: 5.0,
            y: 5.0,
            kind: 's',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 6.0,
            y: 6.0,
            kind: 's',
            start: false,
            selected: false,
        },
        VectorPoint {
            x: 7.0,
            y: 7.0,
            kind: 'm',
            start: true,
            selected: false,
        },
    ];
    assert_eq!(
        serialize_vector_points(&pts, "6.0f", PointF::default()),
        "m 0 -0 l 100 0 102 2 b 1 1 2 2 3 3 s 4 4 5 5 6 6 c m 7 7 l 7 7"
    );
    assert_eq!(
        serialize_vector_points(
            &[VectorPoint {
                x: 1.25,
                y: 2.5,
                kind: 'm',
                start: true,
                selected: false
            }],
            "6.2f",
            PointF::new(1.0, 1.0)
        ),
        "m 2.25 3.5"
    );
}

// parity: VectorPoints.LegacyNumbers
#[test]
fn legacy_numbers() {
    assert_eq!(legacy::c_double("1e2"), Some(100.0));
    assert_eq!(legacy::c_double(" +2.5"), Some(2.5));
    assert_eq!(legacy::c_double("0x10"), Some(16.0));
    assert_eq!(legacy::c_double("1,5"), None);
    assert_eq!(legacy::c_double(""), None);
    assert_eq!(legacy::c_double("1e999"), None);
    assert_eq!(legacy::c_double("--1"), None);
    assert_eq!(legacy::atoi(" -12x"), -12);
    assert_eq!(legacy::atoi("10.7"), 10);
    assert_eq!(legacy::atoi("99999999999"), 2_147_483_647);
    assert_eq!(legacy::getfloat(-0.4, "6.0f"), "-0");
    assert_eq!(legacy::getfloat(2.5, "6.0f"), "2");
    assert_eq!(legacy::getfloat(1.5, "6.2f"), "1.5");
    assert_eq!(legacy::getfloat(3.0, "6.2f"), "3");
    assert_eq!(legacy::to_int(-2.9), -2);
    assert_eq!(legacy::to_int(3e9), i32::MIN);
}

// parity: ClipText.TagOrderAndPlaces
#[test]
fn tag_order_and_places() {
    assert_eq!(
        clip::put_rectangle(
            "{\\an8\\clip(1,2,3,4)\\bord2}T".to_owned(),
            5,
            6,
            7,
            8,
            false
        ),
        "{\\an8\\clip(5,6,7,8)\\bord2}T"
    );
    assert_eq!(
        clip::put_rectangle("{\\an8}T".to_owned(), 5, 6, 7, 8, true),
        "{\\iclip(5,6,7,8)\\an8}T"
    );
    assert_eq!(
        clip::put_rectangle("T".to_owned(), 5, 6, 7, 8, false),
        "{\\clip(5,6,7,8)}T"
    );
    assert_eq!(
        clip::put_rectangle(String::new(), 5, 6, 7, 8, false),
        "{\\clip(5,6,7,8)}"
    );
    assert_eq!(
        clip::put_vector(
            "{\\b1\\iclip(m 0 0 l 1 1)}T".to_owned(),
            "m 5 5 l 6 6",
            None
        ),
        "{\\b1\\iclip(m 5 5 l 6 6)}T"
    );
    assert_eq!(
        clip::put_vector("{\\iclip(m 0 0 l 1 1)}T".to_owned(), "", None),
        "T"
    );
    let mut tag = String::new();
    assert_eq!(
        clip::put_vector("T".to_owned(), "m 1 1", Some(&mut tag)),
        "{\\clip(m 1 1)}T"
    );
    assert_eq!(tag, "iclip(");
    assert_eq!(
        clip::read_vector("{\\clip(2,m 0 0 l 1 1 m 5 5 l 6 6)}").body,
        "m 0 0 l 1 1 m 5 5 l 6 6"
    );
    assert_eq!(
        clip::read_vector("{\\clip(2,m 0 0 l 1 1 m 5 5 l 6 6)}").divisor,
        2
    );
    assert_eq!(clip::read_vector("{\\clip(4,m 0 0)}").divisor, 8);
}

// parity: ClipText.InvertFollowsTheActiveLinesLastClip
#[test]
fn invert_follows_the_active_lines_last_clip() {
    assert_eq!(
        clip::inverted_name("{\\iclip(1,2,3,4)\\clip(m 0 0)}T", false),
        "clip"
    );
    assert_eq!(
        clip::inverted_name("{\\iclip(1,2,3,4)\\clip(m 0 0)}T", true),
        "iclip"
    );
    assert_eq!(clip::inverted_name("T", true), "");
    assert_eq!(
        clip::rename_clips(
            "{\\clip(m 0 0)\\iclip(m 1 1)\\clip(1,2,3,4)}",
            "iclip",
            true
        ),
        Some("{\\iclip(m 0 0)\\iclip(m 1 1)\\clip(1,2,3,4)}".to_owned())
    );
    assert_eq!(clip::rename_clips("{\\clip(1,2,3,4)}", "iclip", true), None);
}

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
    "[Events]\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\clip(m 0 0 l 300 0 300 300)}first\n",
    "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second\n",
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

fn set_up_lines(host: &mut TestHost, first: &str, second: &str) {
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{first}\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{second}\n"
    );
    let mut s = DocumentSession::new(load(&script), false);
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

// parity: ClipGesture.ADragIsOneStepAndEscRestores
#[test]
fn a_drag_is_one_step_and_esc_restores() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    let id = ids(host.s.as_ref().unwrap())[0];
    let steps = host.s.as_ref().unwrap().history_size();
    tool.pointer(
        &at(PointerKind::Press, 100, 0, true, PointerButton::Left),
        &mut host,
    );
    for i in 1..=10 {
        tool.pointer(
            &at(PointerKind::Move, 100 + i, i, true, PointerButton::None),
            &mut host,
        );
    }
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 300 0 300 300)}first"
    );
    tool.pointer(
        &at(PointerKind::Release, 110, 10, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 330 30 300 300)}first"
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
        b"Visual vector clipping tool"
    );
    tool.pointer(
        &at(PointerKind::Press, 110, 10, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 150, 50, true, PointerButton::None),
        &mut host,
    );
    assert!(host.g.is_some());
    host.cancel_with_tool(&mut tool);
    tool.pointer(
        &at(PointerKind::Move, 160, 60, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 160, 60, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 330 30 300 300)}first"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(tool.editor().points[1].x, 330.0);
}

// parity: ClipGesture.KeyNudgeCommitsOnReleaseOncePerPress
#[test]
fn key_nudge_commits_on_release_once_per_press() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = RectangleClipTool::new();
    let id = ids(host.s.as_ref().unwrap())[0];
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .edit_draft_text(id, b"{\\clip(30,30,300,300)}first".to_vec())
    );
    tool.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    let mut d = Key {
        key: keys::RIGHT,
        ..Key::default()
    };
    assert!(tool.key(&d, &mut host));
    for _ in 0..2 {
        let mut repeat = Key {
            auto_repeat: true,
            release: true,
            ..d
        };
        assert!(tool.key(&repeat, &mut host));
        repeat.release = false;
        assert!(tool.key(&repeat, &mut host));
    }
    assert!(host.g.is_some());
    d.release = true;
    assert!(tool.key(&d, &mut host));
    assert!(host.g.is_none());
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(30,30,303,300)}first"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
}

// parity: ClipGesture.TheArrowsMoveTheSelectedPoints
#[test]
fn the_arrows_move_the_selected_points() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let id = ids(host.s.as_ref().unwrap())[0];
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    let all = Key {
        key: keys::A,
        control: true,
        ..Key::default()
    };
    assert!(tool.key(&all, &mut host));
    let press = |tool: &mut VectorClipTool,
                 host: &mut TestHost,
                 k: i32,
                 shift: bool,
                 control: bool,
                 alt: bool| {
        let mut key = Key {
            key: k,
            shift,
            control,
            alt,
            ..Key::default()
        };
        let taken = tool.takes_key(&key);
        assert_eq!(tool.key(&key, host), taken);
        key.release = true;
        let _ = tool.key(&key, host);
        taken
    };
    assert!(press(
        &mut tool,
        &mut host,
        keys::RIGHT,
        false,
        false,
        false
    ));
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 1 0 l 301 0 301 300)}first"
    );
    assert!(press(&mut tool, &mut host, keys::DOWN, true, false, false));
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 1 1 l 301 1 301 301)}first"
    );
    assert!(!press(&mut tool, &mut host, keys::LEFT, false, true, false));
    assert!(!press(&mut tool, &mut host, keys::LEFT, false, false, true));
    assert!(!press(
        &mut tool,
        &mut host,
        i32::from(b'D'),
        false,
        false,
        false
    ));
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 1 1 l 301 1 301 301)}first"
    );
}

// parity: ClipGesture.RemovingTheLastPointCommitsAtOnce
#[test]
fn removing_the_last_point_commits_at_once() {
    for mode in [
        VectorEditor::LINE,
        VectorEditor::BEZIER,
        VectorEditor::SPLINE,
    ] {
        let mut host = TestHost::default();
        set_up(&mut host, false);
        let id = ids(host.s.as_ref().unwrap())[1];
        let mut sel = BTreeSet::new();
        sel.insert(id);
        host.s.as_mut().unwrap().set_selection(Selection {
            active: Some(id),
            selected: sel,
            anchor: Some(id),
            extent: None,
        });
        let mut tool = VectorClipTool::new();
        tool.editor_mut().mode = mode;
        tool.reset(&mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        tool.pointer(
            &at(PointerKind::Press, 176, 108, true, PointerButton::Left),
            &mut host,
        );
        tool.pointer(
            &at(PointerKind::Release, 176, 108, false, PointerButton::Left),
            &mut host,
        );
        assert_eq!(
            line(host.s.as_ref().unwrap(), id).text,
            b"{\\clip(m 528 324)}second"
        );
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
        let all = Key {
            key: keys::A,
            control: true,
            ..Key::default()
        };
        assert!(tool.key(&all, &mut host));
        tool.pointer(
            &at(PointerKind::Press, 176, 108, false, PointerButton::Middle),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(line(host.s.as_ref().unwrap(), id).text, b"second");
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
        tool.pointer(
            &at(PointerKind::Release, 176, 108, false, PointerButton::Middle),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(line(host.s.as_ref().unwrap(), id).text, b"second");
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
        tool.pointer(
            &at(PointerKind::Press, 200, 120, true, PointerButton::Left),
            &mut host,
        );
        tool.pointer(
            &at(PointerKind::Release, 200, 120, false, PointerButton::Left),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(
            line(host.s.as_ref().unwrap(), id).text,
            b"{\\clip(m 600 360)}second"
        );
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 3);
    }
}

// parity: ClipGesture.DeletingEveryPointCommitsAtOnce
#[test]
fn deleting_every_point_commits_at_once() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let id = ids(host.s.as_ref().unwrap())[0];
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::LINE;
    tool.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    let all = Key {
        key: keys::A,
        control: true,
        ..Key::default()
    };
    assert!(tool.key(&all, &mut host));
    let mut del = Key {
        key: keys::DELETE,
        ..Key::default()
    };
    assert!(tool.key(&del, &mut host));
    assert!(host.g.is_none());
    assert_eq!(line(host.s.as_ref().unwrap(), id).text, b"first");
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    del.release = true;
    let _ = tool.key(&del, &mut host);
    assert!(host.g.is_none());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
}

// parity: ClipGesture.ProtectedReferenceRefusesWrites
#[test]
fn protected_reference_refuses_writes() {
    let mut host = TestHost::default();
    set_up(&mut host, true);
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    tool.pointer(
        &at(PointerKind::Press, 100, 0, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 110, 10, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 110, 10, false, PointerButton::Left),
        &mut host,
    );
    assert!(host.g.is_none());
    let id = ids(host.s.as_ref().unwrap())[0];
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 300 0 300 300)}first"
    );
    tool.set_option("invert", 1, &mut host);
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 300 0 300 300)}first"
    );
}

// parity: ClipPlaces.ClipsFromAegisub35AndOlderVersionsReadBackAsWritten
#[test]
fn clips_from_aegisub35_and_older_versions_read_back_as_written() {
    for (clip_str, body) in [
        (
            "{\\clip(m 10.25 20.5 l 300.75 0 300 300.12)}first",
            "m 10.25 20.5 l 300.75 0 300 300.12",
        ),
        (
            "{\\iclip(2,m 20.5 41 l 601.5 0 600 600.24)}first",
            "2,m 20.5 41 l 601.5 0 600 600.24",
        ),
        (
            "{\\clip(m 0 0 l 300 0 300 300)}first",
            "m 0 0 l 300 0 300 300",
        ),
    ] {
        let mut host = TestHost::default();
        set_up_lines(&mut host, clip_str, "second");
        let mut tool = VectorClipTool::new();
        tool.reset(&mut host);
        assert_eq!(tool.body(), body, "{clip_str}");
    }
}

// parity: ClipPlaces.ADragWritesTwoDecimalPlaces
#[test]
fn a_drag_writes_two_decimal_places() {
    let mut host = TestHost::default();
    set_up_lines(&mut host, "{\\clip(m 0 0 l 300 0 300 300)}first", "second");
    host.v.set_script(1000, 1080);
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    tool.pointer(
        &at(PointerKind::Press, 192, 0, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 193, 1, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 193, 1, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(tool.editor().points[1].x, 301.5625);
    let id = ids(host.s.as_ref().unwrap())[0];
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 301.56 3 300 300)}first"
    );
}

// parity: ClipDeparture.OnlyTheInvertButtonInverts
#[test]
fn only_the_invert_button_inverts() {
    let mut host = TestHost::default();
    set_up_lines(
        &mut host,
        "{\\clip(m 0 0 l 300 0 300 300)}first",
        "{\\clip(m 0 0 l 600 0 600 600)}second",
    );
    let first = ids(host.s.as_ref().unwrap())[0];
    let second = ids(host.s.as_ref().unwrap())[1];
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    let mut wheel = at(PointerKind::Wheel, 10, 10, false, PointerButton::None);
    wheel.wheel_steps = 1;
    tool.pointer(&wheel, &mut host);
    assert_eq!(tool.editor().mode, VectorEditor::INVERT_SLOT);
    let steps = host.s.as_ref().unwrap().history_size();
    tool.reset(&mut host);
    let mut sel2 = BTreeSet::new();
    sel2.insert(second);
    host.s.as_mut().unwrap().set_selection(Selection {
        active: Some(second),
        selected: sel2,
        anchor: Some(second),
        extent: None,
    });
    tool.reset(&mut host);
    let mut sel1 = BTreeSet::new();
    sel1.insert(first);
    host.s.as_mut().unwrap().set_selection(Selection {
        active: Some(first),
        selected: sel1,
        anchor: Some(first),
        extent: None,
    });
    tool.reset(&mut host);
    assert!(host.g.is_none());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
    assert_eq!(
        line(host.s.as_ref().unwrap(), first).text,
        b"{\\clip(m 0 0 l 300 0 300 300)}first"
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), second).text,
        b"{\\clip(m 0 0 l 600 0 600 600)}second"
    );
    assert!(tool.set_option("invert", 1, &mut host));
    assert_eq!(
        line(host.s.as_ref().unwrap(), first).text,
        b"{\\iclip(m 0 0 l 300 0 300 300)}first"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    tool.reset(&mut host);
    assert_eq!(
        line(host.s.as_ref().unwrap(), first).text,
        b"{\\iclip(m 0 0 l 300 0 300 300)}first"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
}

// parity: ClipDeparture.AnIncompleteBezierStopsAtTheLastPoint
#[test]
fn an_incomplete_bezier_stops_at_the_last_point() {
    for (clip_text, last_at) in [
        ("{\\clip(m 0 0 b 300 300 600 600)}first", 200),
        ("{\\clip(m 0 0 b 300 300)}first", 100),
    ] {
        let mut host = TestHost::default();
        set_up_lines(&mut host, clip_text, "second");
        let id = ids(host.s.as_ref().unwrap())[0];
        let mut tool = VectorClipTool::new();
        tool.editor_mut().mode = VectorEditor::DRAG;
        tool.reset(&mut host);
        let o = tool.overlay(&host);
        for l in &o.lines {
            assert_ne!(l.argb, 0xFF00_00FF);
            for p in [l.from, l.to] {
                assert!(p.x >= -10.0 && p.x <= 210.0);
                assert!(p.y >= -10.0 && p.y <= 210.0);
            }
        }
        let steps = host.s.as_ref().unwrap().history_size();
        tool.pointer(
            &at(
                PointerKind::Press,
                last_at,
                last_at,
                false,
                PointerButton::Middle,
            ),
            &mut host,
        );
        tool.pointer(
            &at(
                PointerKind::Release,
                last_at,
                last_at,
                false,
                PointerButton::Middle,
            ),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(tool.editor().points.len(), 1);
        assert_eq!(tool.editor().points[0].kind, 'm');
        assert_eq!(
            line(host.s.as_ref().unwrap(), id).text,
            b"{\\clip(m 0 0)}first"
        );
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    }
}

// parity: ClipDeparture.AZeroRectangleLeavesNoPreview
#[test]
fn a_zero_rectangle_leaves_no_preview() {
    for (to_x, to_y) in [(100, 150), (150, 100), (100, 100)] {
        let mut host = TestHost::default();
        set_up_lines(&mut host, "{\\b1}first", "second");
        let id = ids(host.s.as_ref().unwrap())[0];
        let mut tool = RectangleClipTool::new();
        tool.reset(&mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        tool.pointer(
            &at(PointerKind::Press, 100, 100, true, PointerButton::Left),
            &mut host,
        );
        tool.pointer(
            &at(PointerKind::Move, to_x, to_y, true, PointerButton::None),
            &mut host,
        );
        tool.pointer(
            &at(PointerKind::Release, to_x, to_y, false, PointerButton::Left),
            &mut host,
        );
        assert!(host.g.is_none());
        assert!(!tool.shown());
        assert!(tool.overlay(&host).polygons.is_empty());
        assert_eq!(line(host.s.as_ref().unwrap(), id).text, b"{\\b1}first");
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
        tool.pointer(
            &at(PointerKind::Press, 10, 10, true, PointerButton::Left),
            &mut host,
        );
        tool.pointer(
            &at(PointerKind::Move, 110, 60, true, PointerButton::None),
            &mut host,
        );
        tool.pointer(
            &at(PointerKind::Release, 110, 60, false, PointerButton::Left),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(
            line(host.s.as_ref().unwrap(), id).text,
            b"{\\clip(30,30,330,180)\\b1}first"
        );
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    }
}

// parity: ClipDeparture.TheClipIsReadFromTheLineStart
#[test]
fn the_clip_is_read_from_the_line_start() {
    let mut host = TestHost::default();
    set_up_lines(&mut host, "{\\b1}Te{\\clip(30,30,300,300)}xt", "second");
    let id = ids(host.s.as_ref().unwrap())[0];
    let mut tool = RectangleClipTool::new();
    tool.reset(&mut host);
    assert!(!tool.shown());
    assert!(tool.overlay(&host).polygons.is_empty());
    tool.pointer(
        &at(PointerKind::Press, 10, 10, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 110, 60, true, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Release, 110, 60, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(30,30,330,180)\\b1}Te{\\clip(30,30,300,300)}xt"
    );
}

// parity: ClipOverlay.RectangleMaskAndOutline
#[test]
fn rectangle_mask_and_outline() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let id = ids(host.s.as_ref().unwrap())[0];
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .edit_draft_text(id, b"{\\clip(300,150,900,600)}first".to_vec())
    );
    let mut tool = RectangleClipTool::new();
    tool.reset(&mut host);
    let o = tool.overlay(&host);
    assert_eq!(o.polygons.len(), 1);
    assert!(!o.polygons[0].above);
    assert_eq!(o.polygons[0].fill, 0x8800_0000);
    assert_eq!(
        o.polygons[0].points,
        vec![
            PointF::new(0.0, 0.0),
            PointF::new(640.0, 0.0),
            PointF::new(299.0, 50.0),
            PointF::new(100.0, 50.0),
            PointF::new(100.0, 199.0),
            PointF::new(0.0, 360.0),
        ]
    );
    assert_eq!(o.polygons[0].more.len(), 1);
    assert_eq!(o.lines.len(), 4);
    assert_eq!(o.lines[0].from, PointF::new(100.0, 50.0));
    assert_eq!(o.lines[1].from, PointF::new(100.0, 199.0));
    assert_eq!(o.lines[2].from, PointF::new(299.0, 199.0));
    assert_eq!(o.lines[0].argb, 0xFFBB_0000);
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .edit_draft_text(id, b"{\\iclip(300,150,900,600)}first".to_vec())
    );
    tool.reset(&mut host);
    let inv = tool.overlay(&host);
    assert_eq!(
        inv.polygons[0].points,
        vec![
            PointF::new(100.0, 50.0),
            PointF::new(299.0, 50.0),
            PointF::new(299.0, 199.0),
            PointF::new(100.0, 199.0),
        ]
    );
    assert!(inv.polygons[0].more.is_empty());
}

// parity: ClipOverlay.VectorHandlesAndPath
#[test]
fn vector_handles_and_path() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = VectorClipTool::new();
    tool.reset(&mut host);
    let o = tool.overlay(&host);
    assert_eq!(o.lines.len(), 3);
    assert_eq!(o.lines[0].from, PointF::new(0.0, 0.0));
    assert_eq!(o.lines[0].to, PointF::new(100.0, 0.0));
    assert_eq!(o.lines[2].from, PointF::new(100.0, 100.0));
    assert_eq!(o.lines[2].to, PointF::new(0.0, 0.0));
    let handles = o
        .polygons
        .iter()
        .filter(|p| p.above && p.border == 0xFFBB_0000)
        .count();
    assert_eq!(handles, 3);
    let id = ids(host.s.as_ref().unwrap())[0];
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .edit_draft_text(id, b"{\\clip(m 0 0 b 300 0 300 300 0 300)}first".to_vec())
    );
    tool.reset(&mut host);
    let b = tool.overlay(&host);
    let arms = b.lines.iter().filter(|l| l.argb == 0xFF00_00FF).count();
    assert_eq!(arms, 2);
    assert!(b.lines.len() > 6);
}

// parity: ClipOverlay.TheHandleSizeSettingScalesHandlesAndTheirGrab
#[test]
fn the_handle_size_setting_scales_handles_and_their_grab() {
    let handle_width = |o: &Overlay| -> f32 {
        for p in &o.polygons {
            if p.above && p.border == 0xFFBB_0000 {
                let min_x = p.points.iter().map(|pt| pt.x).fold(f32::INFINITY, f32::min);
                let max_x = p
                    .points
                    .iter()
                    .map(|pt| pt.x)
                    .fold(f32::NEG_INFINITY, f32::max);
                return max_x - min_x;
            }
        }
        0.0
    };
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    let normal = handle_width(&tool.overlay(&host));
    assert!(normal > 0.0);
    host.handles = 2.0;
    assert!((handle_width(&tool.overlay(&host)) - 2.0 * normal).abs() < 1e-5);

    let id = ids(host.s.as_ref().unwrap())[0];
    host.handles = 1.0;
    let reach = 100 + (tool.frame(&host).point_area() * 1.5) as i32;
    let drag_from = |tool: &mut VectorClipTool, host: &mut TestHost, x: i32| {
        tool.pointer(
            &at(PointerKind::Press, x, 0, true, PointerButton::Left),
            host,
        );
        tool.pointer(
            &at(PointerKind::Move, x + 20, 20, true, PointerButton::None),
            host,
        );
        tool.pointer(
            &at(PointerKind::Release, x + 20, 20, false, PointerButton::Left),
            host,
        );
    };
    drag_from(&mut tool, &mut host, reach);
    assert_eq!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 300 0 300 300)}first"
    );
    host.handles = 2.0;
    tool.reset(&mut host);
    drag_from(&mut tool, &mut host, reach);
    assert_ne!(
        line(host.s.as_ref().unwrap(), id).text,
        b"{\\clip(m 0 0 l 300 0 300 300)}first"
    );
}

// parity: ClipMask.PreviewLineAboveEverything
#[test]
fn preview_line_above_everything() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = VectorClipTool::new();
    tool.reset(&mut host);
    let lines = tool.preview_lines(&host);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].layer.value, 2_147_483_647);
    assert_eq!(
        lines[0].text,
        b"{\\p1\\bord0\\shad0\\fscx100\\fscy100\\frz0\\1c&H000000&\\1a&H77&\\pos(0,0)\\an7\\iclip(m 0 0 l 300 0 300 300)}m 0 0 l 1920 0 1920 1080 0 1080"
    );
    let mut rect = RectangleClipTool::new();
    rect.reset(&mut host);
    assert!(rect.preview_lines(&host).is_empty());
}

// parity: ClipOptions.LegacyToolbarItems
#[test]
fn legacy_toolbar_items() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = VectorClipTool::new();
    tool.reset(&mut host);
    let options = tool.options(&host);
    assert_eq!(options.len(), 8);
    let roles = [
        "vector-drag",
        "vector-line",
        "vector-bezier",
        "vector-bspline",
        "vector-freehand",
        "vector-point",
        "vector-delete",
        "clip-invert",
    ];
    let tips = [
        "Move points",
        "Add line",
        "Add Bézier curve",
        "Add B-spline",
        "Freehand",
        "Add separate point",
        "Delete point",
        "Invert clip",
    ];
    for i in 0..8 {
        assert_eq!(options[i].icon_role, roles[i]);
        assert_eq!(options[i].tooltip_key, tips[i]);
        assert_eq!(
            options[i].kind,
            if i < 7 {
                ToolOptionKind::Toggle
            } else {
                ToolOptionKind::Action
            }
        );
    }
    assert_eq!(options[4].name, "freehand");
    assert!(tool.set_option("freehand", 1, &mut host));
    assert_eq!(tool.editor().mode, VectorEditor::FREEHAND);
    assert!(tool.options(&host)[4].checked);
    assert!(tool.set_option("mode1", 1, &mut host));
    assert!(options[1].checked);
    assert!(tool.set_option("mode3", 1, &mut host));
    assert_eq!(tool.editor().mode, 3);
    assert!(tool.options(&host)[3].checked);
    let mut wheel = Pointer {
        kind: PointerKind::Wheel,
        wheel_steps: 4,
        ..Pointer::default()
    };
    tool.pointer(&wheel, &mut host);
    assert_eq!(tool.editor().mode, 6);
    assert!(tool.options(&host)[7].checked);
    wheel.control = true;
    tool.pointer(&wheel, &mut host);
    assert_eq!(tool.editor().mode, 6);
    let rect = RectangleClipTool::new();
    assert_eq!(rect.options(&host).len(), 1);
    assert_eq!(rect.options(&host)[0].icon_role, "clip-invert");
}

// parity: ClipMakeTool.OneLinePerFamily
#[test]
fn one_line_per_family() {
    assert_eq!(
        make_visual_tool(Family::RectangleClip).unwrap().family(),
        Family::RectangleClip
    );
    assert_eq!(
        make_visual_tool(Family::VectorClip).unwrap().family(),
        Family::VectorClip
    );
}

// parity: ClipPointer.RectangleEdgesAndCornersShowTheirResizeShapes
#[test]
fn rectangle_edges_and_corners_show_their_resize_shapes() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let id = ids(host.s.as_ref().unwrap())[0];
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .edit_draft_text(id, b"{\\clip(300,150,900,600)}first".to_vec())
    );
    let mut tool = RectangleClipTool::new();
    tool.reset(&mut host);
    let hovers = [
        (100, 125, PointerShape::SizeWE),
        (300, 125, PointerShape::SizeWE),
        (200, 50, PointerShape::SizeNS),
        (200, 200, PointerShape::SizeNS),
        (100, 50, PointerShape::SizeNWSE),
        (300, 200, PointerShape::SizeNWSE),
        (300, 50, PointerShape::SizeNESW),
        (100, 200, PointerShape::SizeNESW),
        (200, 125, PointerShape::Arrow),
        (500, 300, PointerShape::Arrow),
    ];
    for (x, y, shape) in hovers {
        tool.pointer(
            &at(PointerKind::Move, x, y, false, PointerButton::None),
            &mut host,
        );
        assert_eq!(host.pointer_shape(), shape, "{x},{y}");
        tool.pointer(
            &at(PointerKind::Move, 200, 125, false, PointerButton::None),
            &mut host,
        );
        assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    }
    tool.pointer(
        &at(PointerKind::Move, 200, 200, false, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Press, 200, 200, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 260, 250, true, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::SizeNS);
    tool.pointer(
        &at(PointerKind::Release, 260, 250, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::SizeNS);
    tool.pointer(
        &at(PointerKind::Move, 200, 125, false, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}

// parity: ClipPointer.TheVectorClipSetsNoShape
#[test]
fn the_vector_clip_sets_no_shape() {
    let mut host = TestHost::default();
    set_up(&mut host, false);
    let mut tool = VectorClipTool::new();
    tool.editor_mut().mode = VectorEditor::DRAG;
    tool.reset(&mut host);
    tool.pointer(
        &at(PointerKind::Move, 100, 0, false, PointerButton::None),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Press, 100, 0, true, PointerButton::Left),
        &mut host,
    );
    tool.pointer(
        &at(PointerKind::Move, 110, 10, true, PointerButton::None),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
    tool.pointer(
        &at(PointerKind::Release, 110, 10, false, PointerButton::Left),
        &mut host,
    );
    assert_eq!(host.pointer_shape(), PointerShape::Arrow);
}
