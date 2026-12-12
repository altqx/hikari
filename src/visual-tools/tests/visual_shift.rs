use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId, SharedLine};
use hikari_visual_tools::{
    AllTagsCheck, AllTagsEdition, AllTagsNumber, AllTagsSetting, AllTagsStep, AllTagsTool,
    ClashAction, ClashChoice, Family, Gesture, HandleColours, IntRect, Key, LegacyTimebase,
    Overlay, OverlayLine, OverlayPolygon, PointF, Pointer, PointerButton, PointerKind,
    PointerShape, PositionShifterTool, SourceGeometry, Tier, TierMark, ToolNotice, ToolOption,
    ToolOptionKind, ToolValue, ValueEdit, VideoView, VisualHost, VisualTool,
    all_tags_paste_mode::*, all_tags_sections, all_tags_set_preview, all_tags_set_text,
    all_tags_value_names, combine_tiers, default_all_tags, default_all_tags_text, family_info,
    items_in, keys, parse_all_tags, parse_value, same_name_ignoring_case, shift_kind,
    write_all_tags,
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

fn text_of(s: &DocumentSession, id: LineId) -> String {
    String::from_utf8_lossy(&line_of(s, id).text).into_owned()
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

struct TestHost {
    v: VideoView,
    closed: VideoView,
    no_video: bool,
    s: Option<Box<DocumentSession>>,
    g: Option<Gesture>,
    targets: Vec<LineId>,
    hidden: BTreeSet<LineId>,
    time: i64,
    base: LegacyTimebase,
    measure: FixedMeasure,
    caret: (usize, usize),
    logged: Vec<String>,
    bells: i32,
    tags: Vec<AllTagsSetting>,
    history: Vec<String>,
    sent: Vec<String>,
    needs_reset: bool,
    shown_asked: Cell<i32>,
    pointer_shape: PointerShape,
    handle_colours: HandleColours,
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            v: VideoView::default(),
            closed: VideoView::default(),
            no_video: false,
            s: None,
            g: None,
            targets: Vec::new(),
            hidden: BTreeSet::new(),
            time: 0,
            base: LegacyTimebase::default(),
            measure: FixedMeasure,
            caret: (0, 0),
            logged: Vec::new(),
            bells: 0,
            tags: default_all_tags(),
            history: Vec::new(),
            sent: Vec::new(),
            needs_reset: false,
            shown_asked: Cell::new(0),
            pointer_shape: PointerShape::Arrow,
            handle_colours: HandleColours::default(),
        }
    }
}

impl VisualHost for TestHost {
    fn view(&self) -> &VideoView {
        if self.no_video { &self.closed } else { &self.v }
    }

    fn session(&self) -> Option<&DocumentSession> {
        self.s.as_deref()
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
        let shifter = g.history() == family_info(Family::PositionShifter).history.as_bytes();
        let active = self.active_line();
        let several = !(g.targets().len() == 1 && active == Some(g.targets()[0]));
        let session = self.s.as_mut().ok_or(CommandRefusal::Invalid)?;
        let steps = session.history_size();
        let res = g.commit(session);
        if session.history_size() > steps {
            if shifter {
                self.history.push("46".to_owned());
            } else if several {
                self.history.push("dummy 47".to_owned());
            } else {
                self.sent.push("47".to_owned());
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
        Some(&self.measure)
    }

    fn editor_selection(&self) -> (usize, usize) {
        self.caret
    }

    fn set_editor_selection(&mut self, from: usize, to: usize) {
        self.caret = (from, to);
    }

    fn log(&mut self, notice: ToolNotice) {
        let s = match notice {
            ToolNotice::BadRange => "Bad range",
            _ => "",
        };
        self.logged.push(s.to_owned());
    }

    fn bell(&mut self) {
        self.bells += 1;
        self.logged.push("bell".to_owned());
    }

    fn shown_lines(&self) -> Option<Box<dyn Fn(LineId) -> bool + '_>> {
        self.shown_asked.set(self.shown_asked.get() + 1);
        Some(Box::new(|id| !self.hidden.contains(&id)))
    }

    fn all_tags_settings(&self) -> Option<&[AllTagsSetting]> {
        Some(&self.tags)
    }

    fn undo_step(&mut self, revision: u64) -> bool {
        let Some(s) = self.s.as_mut() else {
            return false;
        };
        if self.g.is_some() || s.revision() != revision || s.draft_line().is_some() || !s.can_undo()
        {
            return false;
        }
        s.undo()
    }

    fn pointer_shape(&self) -> PointerShape {
        self.pointer_shape
    }

    fn set_pointer_shape(&mut self, shape: PointerShape) {
        self.pointer_shape = shape;
    }

    fn handle_colours(&self) -> HandleColours {
        self.handle_colours
    }
}

fn flush_host_reset(tool: &mut dyn VisualTool, host: &mut TestHost) {
    if host.needs_reset {
        host.needs_reset = false;
        if !tool.keeps_state_after_commit() {
            tool.reset(host);
        }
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
    styles: Vec<String>,
    lines: Vec<String>,
    translations: Vec<String>,
    hidden: Vec<usize>,
    active: usize,
    select: Vec<usize>,
    caret_from: usize,
    caret_to: usize,
    ops: Vec<String>,
}

fn read_cases() -> Vec<Case> {
    let raw = fs::read_to_string(
        repo_root().join("tests/fixtures/legacy-cases/inputs/visual-t6-cases.txt"),
    )
    .unwrap();
    let mut out = Vec::new();
    let mut c = Case {
        zoom_scale: PointF::new(1.0, 1.0),
        ..Case::default()
    };
    let mut in_ops = false;
    let colours = "&H00FFFFFF,&H00000000,&H00FF0000,&H00000000";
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
        } else if matches!(key, "tool" | "config" | "file" | "loadtags") || in_ops {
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
            let name = tokens.next().unwrap();
            let fs = tokens.next().unwrap();
            let sx = tokens.next().unwrap();
            let sy = tokens.next().unwrap();
            let angle = tokens.next().unwrap();
            let outline = tokens.next().unwrap();
            let shadow = tokens.next().unwrap();
            let an = tokens.next().unwrap();
            let ml = tokens.next().unwrap();
            let mr = tokens.next().unwrap();
            let mv = tokens.next().unwrap();
            c.styles.push(format!(
                "Style: {name},Garamond,{fs},{colours},0,0,0,0,{sx},{sy},0,{angle},0,{outline},{shadow},{an},{ml},{mr},{mv},1"
            ));
        } else if key == "stylecolour" {
            let strip = |s: &str| -> String { s.strip_suffix('&').unwrap_or(s).to_owned() };
            let c1 = strip(tokens.next().unwrap());
            let c2 = strip(tokens.next().unwrap());
            let c3 = strip(tokens.next().unwrap());
            let c4 = strip(tokens.next().unwrap());
            let style = c.styles.last_mut().unwrap();
            let mut comma = style.find(',').unwrap();
            comma = style[comma + 1..].find(',').unwrap() + comma + 1;
            comma = style[comma + 1..].find(',').unwrap() + comma + 1;
            let end = style[comma..].find(",0,0,0,0,").unwrap() + comma;
            *style = format!(
                "{}{c1},{c2},{c3},{c4}{}",
                &style[..comma + 1],
                &style[end..]
            );
        } else if key == "line" {
            let bar = text.find('|').unwrap();
            let mut hdr = text[..bar].split_whitespace();
            let _ = hdr.next();
            let start: i32 = hdr.next().unwrap().parse().unwrap();
            let end: i32 = hdr.next().unwrap().parse().unwrap();
            let style = hdr.next().unwrap();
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
        } else if key == "hidden" {
            for t in tokens {
                c.hidden.push(t.parse().unwrap());
            }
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

fn read_observations() -> BTreeMap<String, Vec<Value>> {
    let raw = fs::read_to_string(
        repo_root()
            .join("tests/fixtures/legacy-observations/local-t6-visual-20261006/observations.jsonl"),
    )
    .unwrap();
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
    v.as_f64().unwrap() as f32
}

fn json_pair(v: &Value) -> PointF {
    let a = v.as_array().unwrap();
    PointF::new(json_f32(&a[0]), json_f32(&a[1]))
}

fn set_up(host: &mut TestHost, c: &Case) {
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
        script.push_str(s);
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
    if all.is_empty() {
        host.s = Some(Box::new(session));
        return;
    }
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
    host.s = Some(Box::new(session));
    host.targets.clear();
    if c.select.is_empty() {
        host.targets.push(active);
    } else {
        for &i in &c.select {
            host.targets.push(all[i]);
        }
    }
    host.hidden.clear();
    for &i in &c.hidden {
        host.hidden.insert(all[i]);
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
            "leave" => PointerKind::Leave,
            "wheel" => PointerKind::Wheel,
            _ => PointerKind::Move,
        },
        ..Pointer::default()
    };
    if kind == "wheel" {
        p.wheel_steps = tokens.next().unwrap().parse().unwrap();
    }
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
        if matches!(p.kind, PointerKind::Press | PointerKind::Release) {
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

fn json_strings(v: &Value, drop_same: bool) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let s = e.as_str().unwrap().to_owned();
            if drop_same && s.ends_with(" same") {
                None
            } else {
                Some(s)
            }
        })
        .collect()
}

fn expect_tags(tags: &[AllTagsSetting], legacy: &[Value]) {
    assert_eq!(tags.len(), legacy.len());
    for (i, (t, o)) in tags.iter().zip(legacy.iter()).enumerate() {
        assert_eq!(t.name, o["name"].as_str().unwrap(), "def {i}");
        assert_eq!(t.tag, o["tag"].as_str().unwrap(), "def {i}");
        assert_eq!(t.range_min, json_f32(&o["min"]), "def {i}");
        assert_eq!(t.range_max, json_f32(&o["max"]), "def {i}");
        assert_eq!(t.step, json_f32(&o["step"]), "def {i}");
        let values = o["values"].as_array().unwrap();
        for v in 0..4 {
            assert_eq!(t.values[v], json_f32(&values[v]), "def {i} value {v}");
        }
        assert_eq!(t.mode as i64, o["mode"].as_i64().unwrap(), "def {i}");
        assert_eq!(
            t.digits_after_dot as i64,
            o["digits"].as_i64().unwrap(),
            "def {i}"
        );
        assert_eq!(
            t.num_of_values as i64,
            o["count"].as_i64().unwrap(),
            "def {i}"
        );
        assert_eq!(t.tag_mode as i64, o["tagMode"].as_i64().unwrap(), "def {i}");
    }
}

fn expect_drawing(overlay: &Overlay, drawn: &[Value], host: &TestHost, ctx: &str) {
    let mut lines: Vec<OverlayLine> = Vec::new();
    let mut polygons: Vec<OverlayPolygon> = Vec::new();
    let mut circles: Vec<(PointF, u32)> = Vec::new();
    let mut texts: Vec<&Value> = Vec::new();
    for d in drawn {
        let kind = d["kind"].as_str().unwrap();
        if kind == "line" {
            let p = d["points"].as_array().unwrap();
            let colour = d["colour"].as_f64().unwrap() as u32;
            for i in 0..p.len().saturating_sub(1) {
                lines.push(OverlayLine {
                    from: json_pair(&p[i]),
                    to: json_pair(&p[i + 1]),
                    width: 2.0,
                    argb: colour,
                });
            }
        } else if kind == "primitive" {
            let ptype = d["type"].as_i64().unwrap();
            let p = d["points"].as_array().unwrap();
            let colours = d["colours"].as_array().unwrap();
            if ptype == 5 {
                polygons.push(OverlayPolygon {
                    points: vec![
                        json_pair(&p[0]),
                        json_pair(&p[1]),
                        json_pair(&p[3]),
                        json_pair(&p[2]),
                    ],
                    fill: colours[0].as_f64().unwrap() as u32,
                    border: 0,
                    more: Vec::new(),
                    above: false,
                });
            } else if ptype == 3
                && p.len() == 5
                && polygons.last().is_some_and(|poly| poly.border == 0)
            {
                polygons.last_mut().unwrap().border = colours[0].as_f64().unwrap() as u32;
            } else if ptype == 6 {
                circles.push((json_pair(&p[0]), colours[0].as_f64().unwrap() as u32));
            }
        } else if kind == "text" {
            texts.push(d);
        }
    }
    assert_eq!(overlay.lines.len(), lines.len(), "{ctx} lines");
    for (i, (a, b)) in overlay.lines.iter().zip(lines.iter()).enumerate() {
        assert_eq!(a.from, b.from, "{ctx} line {i}");
        assert_eq!(a.to, b.to, "{ctx} line {i}");
        assert_eq!(a.argb, b.argb, "{ctx} line {i}");
        assert_eq!(a.width, 2.0, "{ctx} line {i}");
    }
    assert_eq!(overlay.polygons.len(), polygons.len(), "{ctx} polygons");
    for (i, (a, b)) in overlay.polygons.iter().zip(polygons.iter()).enumerate() {
        assert_eq!(a.points, b.points, "{ctx} rect {i}");
        assert_eq!(a.fill, b.fill, "{ctx} rect {i}");
        assert_eq!(a.border, b.border, "{ctx} rect {i}");
    }
    assert_eq!(overlay.circles.len(), circles.len() * 2, "{ctx} circles");
    for (i, (centre, colour)) in circles.iter().enumerate() {
        assert_eq!(overlay.circles[i * 2].centre, *centre, "{ctx} circle {i}");
        assert_eq!(overlay.circles[i * 2].radius, 6.0, "{ctx} circle {i}");
        assert_eq!(overlay.circles[i * 2].argb, *colour, "{ctx} circle {i}");
    }
    assert_eq!(overlay.texts.len(), texts.len(), "{ctx} texts");
    for (i, (t, d)) in overlay.texts.iter().zip(texts.iter()).enumerate() {
        let r = d["rect"].as_array().unwrap();
        assert_eq!(t.text, d["text"].as_str().unwrap(), "{ctx} text {i}");
        assert_eq!(
            t.argb,
            d["colour"].as_f64().unwrap() as u32,
            "{ctx} text {i}"
        );
        assert!(t.outline, "{ctx} text {i}");
        let (w, h) = host.measure_label(&t.text);
        let left = r[0].as_i64().unwrap() as i32;
        let top = r[1].as_i64().unwrap() as i32;
        let right = r[2].as_i64().unwrap() as i32;
        let bottom = r[3].as_i64().unwrap() as i32;
        assert_eq!(
            t.rect.left,
            left + ((right - left) - w) / 2,
            "{ctx} text {i}"
        );
        let align = d["align"].as_i64().unwrap() as i32;
        assert_eq!(
            t.rect.top,
            if (align & 0x8) != 0 { bottom - h } else { top },
            "{ctx} text {i}"
        );
    }
}

fn departure_case(texts: &[&str]) -> Case {
    let mut c = Case {
        client_w: 640,
        client_h: 400,
        panel: 40,
        frame: SourceGeometry {
            width: 1280,
            height: 720,
            sar_num: 0,
            sar_den: 1,
        },
        zoom_scale: PointF::new(1.0, 1.0),
        script_w: 1920,
        script_h: 1080,
        time: 1500,
        fps: 25.0,
        styles: vec![
            "Style: Default,Garamond,40,&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,0,2,2,2,20,20,20,1"
                .to_owned(),
        ],
        ..Case::default()
    };
    for &text in texts {
        c.lines.push(format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}"
        ));
        c.translations.push(String::new());
    }
    c
}

fn hydra_case(texts: &[&str], picked: bool) -> Case {
    let mut c = departure_case(texts);
    if picked {
        for i in 0..c.lines.len() {
            c.select.push(i);
        }
    }
    c
}

fn pointer_at(kind: PointerKind, x: i32, y: i32, button: PointerButton, left: bool) -> Pointer {
    Pointer {
        kind,
        x,
        y,
        button,
        left_down: left,
        ..Pointer::default()
    }
}

fn value_named<'a>(values: &'a [ToolValue], name: &str) -> Option<&'a ToolValue> {
    values.iter().find(|v| v.name == name)
}

// parity: AllTagsDefinitions.DefaultsAreLegacysTwentyTwo
#[test]
fn defaults_are_legacys_twenty_two() {
    let tags = default_all_tags();
    assert_eq!(tags.len(), 22);
    assert_eq!(tags[0].name, "blur");
    assert_eq!(tags[0].step, 0.5);
    assert_eq!(tags[0].digits_after_dot, 1);
    assert_eq!(tags[0].tag_mode, PASTE_INSERT);
    assert_eq!(tags[7].tag, "1c");
    assert_eq!(tags[7].num_of_values, 3);
    assert_eq!(tags[20].tag, "pos");
    assert_eq!(tags[20].mode, 1);
    assert_eq!(tags[20].tag_mode, PASTE_MULTIPLY);
    assert_eq!(tags[21].tag, "t");
    assert_eq!(tags[21].num_of_values, 2);
    let fresh = AllTagsSetting::named("fsp");
    assert_eq!(fresh.tag, "fsp");
    assert_eq!(fresh.range_max, 100.0);
    assert_eq!(fresh.step, 1.0);
    assert_eq!(fresh.num_of_values, 1);
}

// parity: AllTagsDefinitions.ATextWithoutTheVersionGivesTheDefaultsAndReplacesIt
#[test]
fn a_text_without_the_version_gives_the_defaults_and_replaces_it() {
    let mut write = true;
    assert_eq!(parse_all_tags("", Some(&mut write)), default_all_tags());
    assert!(!write);
    assert_eq!(
        parse_all_tags("Tag: old, blur, 0, 10, 1, 1, 0, 0, 0\n", Some(&mut write)),
        default_all_tags()
    );
    assert!(write);
    assert!(parse_all_tags("HYDRA2.0\n", Some(&mut write)).is_empty());
    assert!(!write);
    assert!(write_all_tags(&[]).is_empty());
}

// parity: AllTagsEdition.EachChangeIsKeptAndUndoneInSteps
#[test]
fn each_change_is_kept_and_undone_in_steps() {
    let mut e = AllTagsEdition::new(default_all_tags(), 40);
    assert_eq!(e.selection(), 0);
    assert_eq!(e.current().name, "blur");
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "5", None),
        AllTagsCheck::Ok
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "50", None),
        AllTagsCheck::Ok
    );
    assert_eq!(e.tags()[0].range_max, 50.0);
    assert_eq!(e.undo_step(), AllTagsStep::EditRange as i32);
    assert_eq!(
        e.set_number(AllTagsNumber::Step, "0,25", None),
        AllTagsCheck::Ok
    );
    assert_eq!(e.current().step, 0.25);
    assert_eq!(
        e.set_number(AllTagsNumber::Value0, "2.5", None),
        AllTagsCheck::Ok
    );
    assert_eq!(e.set_tag(" \\bord\t"), AllTagsCheck::Ok);
    assert_eq!(e.current().tag, "bord");
    assert_eq!(e.set_tag("\\\\be"), AllTagsCheck::Ok);
    assert_eq!(e.current().tag, "be");
    e.set_count(2);
    e.set_change_option(PASTE_MULTIPLY_PLUS);
    e.set_placing(2);
    assert_eq!(e.current().num_of_values, 2);
    assert_eq!(e.current().tag_mode, PASTE_MULTIPLY_PLUS);
    assert_eq!(e.current().mode, 2);
    for step in [
        AllTagsStep::ChangePlacing,
        AllTagsStep::ChangeOption,
        AllTagsStep::EditCount,
        AllTagsStep::EditTag,
        AllTagsStep::EditValue,
        AllTagsStep::EditStep,
        AllTagsStep::EditRange,
    ] {
        assert_eq!(e.undo_step(), step as i32);
        assert!(e.undo());
    }
    assert!(!e.can_undo());
    assert_eq!(e.tags(), default_all_tags());
    assert!(e.redo());
    assert_eq!(e.current().range_max, 50.0);
}

// parity: AllTagsEdition.AValueTheToolCannotUseIsRefusedAndTheLastKept
#[test]
fn a_value_the_tool_cannot_use_is_refused_and_the_last_kept() {
    let mut e = AllTagsEdition::new(default_all_tags(), 7);
    let mut taken = String::new();
    assert_eq!(e.set_name("", None), AllTagsCheck::Empty);
    assert_eq!(e.set_name("a,b", None), AllTagsCheck::Separator);
    assert_eq!(e.set_name("BLUR", Some(&mut taken)), AllTagsCheck::Taken);
    assert_eq!(taken, "blur");
    assert_eq!(e.set_tag(""), AllTagsCheck::Empty);
    assert_eq!(e.set_tag("\\"), AllTagsCheck::Empty);
    assert_eq!(e.set_tag(" \\ "), AllTagsCheck::Empty);
    assert_eq!(e.set_tag("1c,2"), AllTagsCheck::Separator);
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "-", None),
        AllTagsCheck::NotANumber
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "1e9", None),
        AllTagsCheck::OutOfRange
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "inf", None),
        AllTagsCheck::NotANumber
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "-5", None),
        AllTagsCheck::MaxNotAboveMin
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Min, "300", None),
        AllTagsCheck::MinNotBelowMax
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Step, "0", None),
        AllTagsCheck::StepNotPositive
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Step, "200", None),
        AllTagsCheck::StepTooLarge
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Max, "1", None),
        AllTagsCheck::StepTooLarge
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Digits, "7", None),
        AllTagsCheck::OutOfRange
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Digits, "1.5", None),
        AllTagsCheck::OutOfRange
    );
    assert_eq!(*e.current(), default_all_tags()[7]);
    assert!(!e.can_undo());
    assert_eq!(
        e.set_number(AllTagsNumber::Digits, "2", None),
        AllTagsCheck::Ok
    );
    assert_eq!(
        e.set_number(AllTagsNumber::Step, "127.5", None),
        AllTagsCheck::Ok
    );
}

// parity: AllTagsEdition.TiersKeepTheirOwnNamesAndCopyOrMoveInOneStep
#[test]
fn tiers_keep_their_own_names_and_copy_or_move_in_one_step() {
    let mut ours = AllTagsSetting::named("Blur");
    ours.mark = TierMark {
        tier: Tier::Project,
        hidden: false,
    };
    let mine = default_all_tags();
    let mine_len = mine.len();
    let mut e = AllTagsEdition::new(combine_tiers(vec![ours], mine, same_name_ignoring_case), 1);
    assert_eq!(e.current().name, "blur");
    assert!(e.read_only());
    assert_eq!(e.set_tag("be"), AllTagsCheck::Ok);
    assert!(!e.can_undo());
    assert!(e.tier_clash().is_some());
    assert!(e.send_to_other_tier(
        false,
        &ClashChoice {
            action: ClashAction::Replace,
            new_name: String::new(),
        },
        ""
    ));
    assert_eq!(e.undo_step(), AllTagsStep::CopyToTier as i32);
    assert_eq!(e.selection(), 0);
    assert_eq!(e.current().tag, "blur");
    assert_eq!(items_in(e.tags(), Tier::Project).len(), 1);
    e.add_tag(Tier::Project);
    assert_eq!(e.selection(), 1);
    assert_eq!(e.current().mark.tier, Tier::Project);
    e.select(5);
    assert!(e.tier_clash().is_none());
    assert!(e.send_to_other_tier(true, &ClashChoice::default(), ""));
    assert_eq!(e.undo_step(), AllTagsStep::MoveToTier as i32);
    assert_eq!(e.current().mark.tier, Tier::Project);
    assert_eq!(items_in(e.tags(), Tier::Mine).len(), mine_len - 1);
    e.restore_defaults();
    assert_eq!(items_in(e.tags(), Tier::Project).len(), 3);
    assert_eq!(items_in(e.tags(), Tier::Mine).len(), mine_len);
}

// parity: AllTagsEdition.NewDuplicateDeleteReplaceAndRestore
#[test]
fn new_duplicate_delete_replace_and_restore() {
    let mut e = AllTagsEdition::new(default_all_tags(), 3);
    e.add_tag(Tier::Mine);
    assert_eq!(e.selection(), 22);
    assert_eq!(e.current().name, "New tag");
    assert!(e.current().tag.is_empty());
    assert_eq!(e.current().range_max, 100.0);
    assert_eq!(e.current().step, 1.0);
    assert_eq!(e.usable().len(), 22);
    assert_eq!(e.set_tag("be"), AllTagsCheck::Ok);
    assert_eq!(e.usable().len(), 23);
    e.add_tag(Tier::Mine);
    assert_eq!(e.current().name, "New tag 2");
    e.select(0);
    e.duplicate();
    assert_eq!(e.selection(), 1);
    assert_eq!(e.current().name, "blur copy");
    assert_eq!(e.current().tag, "blur");
    let mut taken = String::new();
    assert_eq!(e.set_name("Border", Some(&mut taken)), AllTagsCheck::Taken);
    e.replace_named("Border");
    assert_eq!(e.current().name, "Border");
    assert_eq!(e.current().tag, "blur");
    assert_eq!(e.tags().len(), 24);
    assert_eq!(e.undo_step(), AllTagsStep::ReplaceTag as i32);
    assert!(e.remove());
    assert_eq!(e.undo_step(), AllTagsStep::DeleteTag as i32);
    e.select(5);
    let name = e.current().name.clone();
    e.restore_defaults();
    assert_eq!(e.tags(), default_all_tags());
    assert_eq!(e.current().name, name);
    assert_eq!(e.undo_step(), AllTagsStep::RestoreDefaults as i32);
    assert!(e.undo());
    assert_eq!(e.tags().len(), 23);
    assert!(e.undo_all());
    assert_eq!(e.tags(), default_all_tags());
    assert_eq!(e.undo_step(), AllTagsStep::UndoAll as i32);

    let mut one = AllTagsEdition::new(vec![AllTagsSetting::named("x")], 0);
    assert!(!one.remove());

    let mut glow = AllTagsSetting::named("glow");
    glow.tag = "be".to_owned();
    let mut draft = AllTagsEdition::new(vec![glow.clone()], 0);
    draft.add_tag(Tier::Mine);
    assert!(draft.can_remove());
    draft.select(0);
    assert!(!draft.can_remove());
    assert!(!draft.remove());
    draft.select(1);
    let mut taken_name = String::new();
    assert_eq!(
        draft.set_name("Glow", Some(&mut taken_name)),
        AllTagsCheck::TakenLastUsable
    );
    assert_eq!(taken_name, "glow");
    draft.replace_named("Glow");
    assert_eq!(draft.tags().len(), 2);
    assert_eq!(draft.usable(), vec![glow.clone()]);
    assert_eq!(draft.set_tag("blur"), AllTagsCheck::Ok);
    assert_eq!(draft.set_name("Glow", None), AllTagsCheck::Taken);
    draft.replace_named("Glow");
    assert_eq!(draft.tags().len(), 1);
    assert_eq!(draft.current().tag, "blur");
    assert!(draft.undo());
    assert!(draft.undo());
    assert!(draft.remove());
    assert_eq!(draft.tags(), vec![glow]);

    let mut border = AllTagsSetting::named("border");
    border.tag = "bord".to_owned();
    let replaced = all_tags_set_preview(&border, "{\\bord5\\i1}text");
    assert_eq!(
        format!("{}{}{}", replaced.before, replaced.tag, replaced.after),
        "{\\bord0\\i1}text"
    );
    assert_eq!(replaced.tag, "\\bord0");
    let placed = all_tags_set_preview(&border, "text");
    assert_eq!(
        format!("{}{}{}", placed.before, placed.tag, placed.after),
        "{\\bord0}text"
    );
    let empty = all_tags_set_preview(&border, "");
    assert_eq!(
        format!("{}{}{}", empty.before, empty.tag, empty.after),
        "{\\bord0}"
    );

    let mut wide = AllTagsSetting::named("wide");
    wide.tag = "fscx".to_owned();
    wide.range_min = 0.0;
    wide.range_max = 100.0;
    wide.step = 50.0;
    let mut ranged = AllTagsEdition::new(vec![wide], 0);
    let mut limit = -1.0_f32;
    assert_eq!(
        ranged.set_number(AllTagsNumber::Max, "80", Some(&mut limit)),
        AllTagsCheck::StepTooLarge
    );
    assert_eq!(limit, 40.0);
    assert_eq!(
        ranged.set_number(AllTagsNumber::Max, "-5", Some(&mut limit)),
        AllTagsCheck::MaxNotAboveMin
    );
    assert_eq!(limit, 0.0);
    assert_eq!(
        ranged.set_number(AllTagsNumber::Min, "100", Some(&mut limit)),
        AllTagsCheck::MinNotBelowMax
    );
    assert_eq!(limit, 100.0);
}

// parity: AllTagsEdition.TheStripsNamesSectionsAndSetText
#[test]
fn the_strips_names_sections_and_set_text() {
    let tags = default_all_tags();
    let by_name = |n: &str| tags.iter().find(|t| t.name == n).unwrap().clone();
    let list = vec![
        by_name("blur"),
        by_name("fax"),
        AllTagsSetting::named("glow"),
    ];
    assert_eq!(all_tags_sections(&list), vec![0, 1, 2]);
    assert_eq!(all_tags_value_names(&by_name("blur")), vec!["Value"]);
    assert_eq!(
        all_tags_value_names(&by_name("color1")),
        vec!["R", "G", "B"]
    );
    assert_eq!(all_tags_value_names(&by_name("position")), vec!["X", "Y"]);
    assert_eq!(all_tags_value_names(&by_name("fading")), vec!["In", "Out"]);
    assert_eq!(
        all_tags_value_names(&by_name("tanimation")),
        vec!["Start", "End"]
    );
    let mut three = AllTagsSetting::named("be");
    three.num_of_values = 3;
    assert_eq!(all_tags_value_names(&three), vec!["1", "2", "3"]);
    let mut blur = by_name("blur");
    blur.values[0] = 2.5;
    assert_eq!(all_tags_set_text(&blur), "\\blur2.5");
    let mut colour = by_name("color1");
    colour.values = [250.0, 214.0, 92.0, 0.0];
    assert_eq!(all_tags_set_text(&colour), "\\1c&H5CD6FA&");
    let mut alpha = by_name("alpha");
    alpha.values[0] = 128.0;
    assert_eq!(all_tags_set_text(&alpha), "\\alpha&H80&");
    let mut fad = by_name("fading");
    fad.values = [200.0, 350.0, 0.0, 0.0];
    assert_eq!(all_tags_set_text(&fad), "\\fad(200,350)");
    assert_eq!(all_tags_set_text(&by_name("tanimation")), "\\t(0,0,)");
}

// parity: VisualShiftEdit.EscEndsTheDragWithoutAStep
#[test]
fn esc_ends_the_drag_without_a_step() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &departure_case(&["{\\pos(960,540)\\blur2}Hello"]),
    );
    let steps = host.s.as_ref().unwrap().history_size();
    {
        let mut shifter = PositionShifterTool::new();
        shifter.selected(&mut host);
        shifter.reset(&mut host);
        shifter.pointer(
            &pointer_at(PointerKind::Press, 320, 180, PointerButton::Left, true),
            &mut host,
        );
        shifter.pointer(
            &pointer_at(PointerKind::Move, 340, 180, PointerButton::None, true),
            &mut host,
        );
        assert!(host.g.is_some());
        host.cancel_gesture();
        shifter.reset(&mut host);
        assert!(host.g.is_none());
        shifter.pointer(
            &pointer_at(PointerKind::Move, 360, 180, PointerButton::None, true),
            &mut host,
        );
        shifter.pointer(
            &pointer_at(PointerKind::Release, 360, 180, PointerButton::Left, false),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
        let active = host.active_line().unwrap();
        assert_eq!(
            text_of(host.s.as_ref().unwrap(), active),
            "{\\pos(960,540)\\blur2}Hello"
        );
    }
    {
        let mut tags = AllTagsTool::new();
        tags.set_legacy_sliders(true);
        tags.set_toggled(0, None);
        tags.selected(&mut host);
        tags.reset(&mut host);
        let thumb = (30.0 + 2.0 * 5.8_f32) as i32;
        tags.pointer(
            &pointer_at(PointerKind::Press, thumb, 30, PointerButton::Left, true),
            &mut host,
        );
        tags.pointer(
            &pointer_at(PointerKind::Move, 100, 30, PointerButton::None, true),
            &mut host,
        );
        assert!(host.g.is_some());
        host.cancel_gesture();
        tags.reset(&mut host);
        assert!(!tags.sliders()[0].holding);
        tags.pointer(
            &pointer_at(PointerKind::Move, 150, 30, PointerButton::None, true),
            &mut host,
        );
        tags.pointer(
            &pointer_at(PointerKind::Release, 150, 30, PointerButton::Left, false),
            &mut host,
        );
        assert!(host.g.is_none());
        assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
        let active = host.active_line().unwrap();
        assert_eq!(
            text_of(host.s.as_ref().unwrap(), active),
            "{\\pos(960,540)\\blur2}Hello"
        );
    }
}

// parity: VisualShiftEdit.TheXAndYFieldsShiftTheToggledKindsAsOneStepEachEnter
#[test]
fn the_x_and_y_fields_shift_the_toggled_kinds_as_one_step_each_enter() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &departure_case(&["{\\pos(960,540)\\clip(0,0,10,10)\\org(1,1)}Hello"]),
    );
    let steps = host.s.as_ref().unwrap().history_size();
    let mut shifter = PositionShifterTool::new();
    shifter.selected(&mut host);
    shifter.reset(&mut host);
    shifter.set_toggled(shift_kind::POSITION | shift_kind::CLIP, Some(&mut host));
    let values = shifter.values(&host);
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].icon_role, "shift-by-x");
    assert_eq!(values[1].text, "0");
    assert!(!shifter.set_value("shiftX", "-12.5", &mut host, ValueEdit::Sample));
    assert!(shifter.set_value("shiftX", "-12.5", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut shifter, &mut host);
    let active = host.active_line().unwrap();
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), active),
        "{\\pos(947.5,540)\\clip(-12.5,0,-2.5,10)\\org(1,1)}Hello"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert!(shifter.set_value("shiftY", "2", &mut host, ValueEdit::Commit));
    flush_host_reset(&mut shifter, &mut host);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), active),
        "{\\pos(935,542)\\clip(-25,2,-15,12)\\org(1,1)}Hello"
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
    assert_eq!(shifter.values(&host)[0].text, "-12.5");
}

// parity: VisualShiftEdit.ALargeBatchAsksForTheShownLinesOnce
#[test]
fn a_large_batch_asks_for_the_shown_lines_once() {
    let mut host = TestHost::default();
    let mut c = departure_case(&[]);
    for i in 0..2000usize {
        c.lines.push(format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\pos(960,540)\\blur2}}Line {i}"
        ));
        c.translations.push(String::new());
        c.select.push(i);
        if i % 3 == 1 {
            c.hidden.push(i);
        }
    }
    set_up(&mut host, &c);
    let shown: Vec<LineId> = host
        .targets
        .iter()
        .copied()
        .filter(|id| !host.hidden.contains(id))
        .collect();
    {
        let mut shifter = PositionShifterTool::new();
        shifter.selected(&mut host);
        shifter.reset(&mut host);
        host.shown_asked.set(0);
        shifter.pointer(
            &pointer_at(PointerKind::Press, 320, 180, PointerButton::Left, true),
            &mut host,
        );
        assert!(host.g.is_some());
        assert_eq!(host.shown_asked.get(), 1);
        assert_eq!(host.g.as_ref().unwrap().targets(), shown.as_slice());
        host.cancel_gesture();
        shifter.reset(&mut host);
    }
    {
        let mut tags = AllTagsTool::new();
        tags.set_legacy_sliders(true);
        tags.set_toggled(0, None);
        tags.selected(&mut host);
        tags.reset(&mut host);
        host.shown_asked.set(0);
        let thumb = (30.0 + 2.0 * 5.8_f32) as i32;
        tags.pointer(
            &pointer_at(PointerKind::Press, thumb, 30, PointerButton::Left, true),
            &mut host,
        );
        tags.pointer(
            &pointer_at(PointerKind::Move, 100, 30, PointerButton::None, true),
            &mut host,
        );
        assert!(host.g.is_some());
        assert_eq!(host.shown_asked.get(), 1);
        assert_eq!(host.g.as_ref().unwrap().targets(), shown.as_slice());
        host.cancel_gesture();
        tags.reset(&mut host);
    }
}

// parity: VisualShiftDeparture.TheTextGradientKeepsAHardSpaceAfterABlock
#[test]
fn the_text_gradient_keeps_a_hard_space_after_a_block() {
    let mut host = TestHost::default();
    set_up(&mut host, &departure_case(&["\\hAb c{\\i1}d\\Ne\\h"]));
    let mut tags = AllTagsTool::new();
    tags.set_legacy_sliders(true);
    tags.set_toggled(PASTE_GRADIENT_TEXT_INCREASE << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    tags.pointer(
        &pointer_at(PointerKind::Press, 41, 30, PointerButton::Left, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Move, 100, 30, PointerButton::None, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Release, 100, 30, PointerButton::Left, false),
        &mut host,
    );
    let active = host.active_line().unwrap();
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), active),
        "{\\blur0}\\hA{\\blur0.5}b {\\blur0.9}c{\\i1\\blur1.4}d\\N{\\blur1.9}e\\h"
    );
    tags.set_toggled(PASTE_GRADIENT_TEXT_DECREASE << 20, Some(&mut host));
    tags.reset(&mut host);
    tags.pointer(
        &pointer_at(PointerKind::Press, 100, 38, PointerButton::Left, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Release, 100, 38, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), active),
        "{\\blur12.1}\\hA{\\blur9.6}b {\\blur6.9}c{\\i1\\blur4.4}d\\N{\\blur1.9}e\\h"
    );
}

// parity: VisualShiftDeparture.TheTextGradientKeepsALineBreakAfterABlock
#[test]
fn the_text_gradient_keeps_a_line_break_after_a_block() {
    let mut host = TestHost::default();
    set_up(&mut host, &departure_case(&["A{\\i1}\\Nb c"]));
    let mut tags = AllTagsTool::new();
    tags.set_legacy_sliders(true);
    tags.set_toggled(PASTE_GRADIENT_TEXT_INCREASE << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    tags.pointer(
        &pointer_at(PointerKind::Press, 41, 30, PointerButton::Left, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Move, 100, 30, PointerButton::None, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Release, 100, 30, PointerButton::Left, false),
        &mut host,
    );
    let text = text_of(host.s.as_ref().unwrap(), host.active_line().unwrap());
    assert!(!text.contains("\\{"), "{text}");
    assert_eq!(text, "{\\blur0}A{\\i1\\blur0.9}\\Nb {\\blur1.9}c");
}

// parity: VisualShiftDeparture.AVectorClipsScaleIsEachLinesOwn
#[test]
fn a_vector_clips_scale_is_each_lines_own() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &departure_case(&[
            "{\\clip(3,m 0 0 l 1200 0 1200 1200)}A",
            "{\\clip(m 30 30 l 300 30 300 300)}B",
        ]),
    );
    let mut shifter = PositionShifterTool::new();
    shifter.set_toggled(shift_kind::CLIP, None);
    shifter.selected(&mut host);
    shifter.reset(&mut host);
    assert_eq!(shifter.vector_clip_scale(), 4.0);
    let second = ids(host.s.as_ref().unwrap())[1];
    host.s.as_mut().unwrap().set_selection(Selection {
        active: Some(second),
        selected: BTreeSet::from([second]),
        anchor: Some(second),
        extent: None,
    });
    host.targets = vec![second];
    shifter.reset(&mut host);
    assert_eq!(shifter.vector_clip_scale(), 1.0);
    assert_eq!(shifter.elements().len(), 1);
    let pts = shifter.elements()[0].points.as_ref().unwrap();
    assert_eq!(pts[0].x, 10.0);
    assert_eq!(pts[2].y, 100.0);
}

// parity: VisualShiftHandles.AClipAndADrawingAreNamedApart
#[test]
fn a_clip_and_a_drawing_are_named_apart() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &departure_case(&[
            "{\\clip(m 30 30 l 300 30 300 300)}A",
            "{\\pos(400,400)\\p1}m 0 0 l 100 0 100 100{\\p0}",
        ]),
    );
    let rows = ids(host.s.as_ref().unwrap());
    let mut shifter = PositionShifterTool::new();
    shifter.set_toggled(shift_kind::CLIP | shift_kind::DRAWING, None);
    shifter.selected(&mut host);
    let mut names_on = |line: LineId| {
        host.s.as_mut().unwrap().set_selection(Selection {
            active: Some(line),
            selected: BTreeSet::from([line]),
            anchor: Some(line),
            extent: None,
        });
        host.targets = vec![line];
        shifter.reset(&mut host);
        let names: BTreeSet<i32> = shifter
            .overlay(&host)
            .named
            .iter()
            .map(|h| h.name)
            .collect();
        names
    };
    assert_eq!(names_on(rows[0]), BTreeSet::from([3]));
    assert_eq!(names_on(rows[1]), BTreeSet::from([4]));
}

// parity: VisualShiftDeparture.ADragKeepsTheExactOffset
#[test]
fn a_drag_keeps_the_exact_offset() {
    let mut host = TestHost::default();
    set_up(&mut host, &departure_case(&["{\\pos(961,541)}Hello"]));
    let mut shifter = PositionShifterTool::new();
    shifter.selected(&mut host);
    shifter.reset(&mut host);
    assert_eq!(shifter.elements().len(), 1);
    let handle = shifter.elements()[0].elem;
    shifter.pointer(
        &pointer_at(PointerKind::Press, 320, 180, PointerButton::Left, true),
        &mut host,
    );
    shifter.pointer(
        &pointer_at(PointerKind::Move, 330, 180, PointerButton::None, true),
        &mut host,
    );
    assert_eq!(shifter.elements()[0].elem.x, handle.x + 10.0);
    assert_eq!(shifter.elements()[0].elem.y, handle.y);
    shifter.pointer(
        &pointer_at(PointerKind::Release, 330, 180, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), host.active_line().unwrap()),
        "{\\pos(991,541)}Hello"
    );
}

// parity: VisualShiftDeparture.AVectorClipKeepsTwoDecimalPlacesAndARectangleWholeUnits
#[test]
fn a_vector_clip_keeps_two_decimal_places_and_a_rectangle_whole_units() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &departure_case(&[
            "{\\clip(m 10.25 20.5 l 100 20.5 100 100)}A",
            "{\\clip(10,20,100,101)}B",
        ]),
    );
    let mut shifter = PositionShifterTool::new();
    shifter.set_toggled(shift_kind::CLIP, None);
    shifter.selected(&mut host);
    let lines = ids(host.s.as_ref().unwrap());
    let drag = |host: &mut TestHost, shifter: &mut PositionShifterTool, line: LineId| {
        host.s.as_mut().unwrap().set_selection(Selection {
            active: Some(line),
            selected: BTreeSet::from([line]),
            anchor: Some(line),
            extent: None,
        });
        host.targets = vec![line];
        shifter.reset(host);
        assert_eq!(shifter.elements().len(), 1);
        let x = shifter.elements()[0].elem.x.round() as i32;
        let y = shifter.elements()[0].elem.y.round() as i32;
        shifter.pointer(
            &pointer_at(PointerKind::Press, x, y, PointerButton::Left, true),
            host,
        );
        shifter.pointer(
            &pointer_at(PointerKind::Move, x + 10, y, PointerButton::None, true),
            host,
        );
        shifter.pointer(
            &pointer_at(PointerKind::Release, x + 10, y, PointerButton::Left, false),
            host,
        );
    };
    drag(&mut host, &mut shifter, lines[0]);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), lines[0]),
        "{\\clip(m 40.25 20.5 l 130 20.5 130 100)}A"
    );
    drag(&mut host, &mut shifter, lines[1]);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), lines[1]),
        "{\\clip(40,20,130,101)}B"
    );
}

// parity: VisualShiftDeparture.OneWheelStepIsOneHistoryStep
#[test]
fn one_wheel_step_is_one_history_step() {
    let mut host = TestHost::default();
    let mut c = departure_case(&["{\\1c&H102030&}Colour"]);
    c.caret_from = 1;
    c.caret_to = 1;
    set_up(&mut host, &c);
    let mut tags = AllTagsTool::new();
    tags.set_legacy_sliders(true);
    tags.set_toggled((PASTE_INSERT << 20) + 7, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    let mut wheel = pointer_at(PointerKind::Wheel, 300, 200, PointerButton::None, false);
    wheel.wheel_steps = 1;
    tags.pointer(&wheel, &mut host);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(host.sent.len(), 1);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), host.active_line().unwrap()),
        "{\\1c&H112131&}Colour"
    );
}

// parity: HydraStrip.EveryDefinitionTakesEveryChangeOption
#[test]
fn every_definition_takes_every_change_option() {
    let defaults = default_all_tags();
    assert_eq!(defaults.len(), 22);
    for (def, d) in defaults.iter().enumerate() {
        for mode in PASTE_ADD..=PASTE_GRADIENT_LINE_DECREASE {
            let mut host = TestHost::default();
            set_up(
                &mut host,
                &hydra_case(
                    &[
                        "{\\pos(960,540)}Hello there",
                        "Second line",
                        "{\\an7}Third line",
                    ],
                    true,
                ),
            );
            let mut tags = AllTagsTool::new();
            tags.set_toggled((mode << 20) + def as i32, None);
            tags.selected(&mut host);
            tags.reset(&mut host);
            let values = tags.values(&host);
            assert!(!values.is_empty(), "{} mode {mode}", d.tag);
            let marked = values.iter().find(|v| v.marked).unwrap();
            let now = parse_value(&marked.text).unwrap();
            let mut to = now + 3.0 * f64::from(d.step);
            if (marked.name.starts_with("value") || marked.name.starts_with("to"))
                && to > f64::from(d.range_max)
            {
                to = now - 3.0 * f64::from(d.step);
            }
            let steps = host.s.as_ref().unwrap().history_size();
            assert!(
                tags.set_value(
                    &marked.name,
                    &format!("{to:.6}"),
                    &mut host,
                    ValueEdit::Commit
                ),
                "{} mode {mode}",
                d.tag
            );
            assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
            let last_step = host
                .s
                .as_ref()
                .unwrap()
                .step_name(host.s.as_ref().unwrap().history_size() - 1)
                .unwrap();
            assert_eq!(last_step, b"Visual Hydra tool");
            assert!(host.g.is_none());
            let tag = format!("\\{}", d.tag);
            for &id in &host.targets {
                let t = text_of(host.s.as_ref().unwrap(), id);
                assert!(t.contains(&tag), "{} mode {mode}: {t}", d.tag);
            }
        }
    }
}

// parity: HydraStrip.SetsPlacingsOnTheActiveLine
#[test]
fn sets_placings_on_the_active_line() {
    let defaults = default_all_tags();
    for (def, d) in defaults.iter().enumerate() {
        for placing in 0..3 {
            let mut host = TestHost::default();
            let mut c = hydra_case(&["{\\pos(960,540)}Hello there"], false);
            c.caret_from = 20;
            c.caret_to = 20;
            set_up(&mut host, &c);
            host.caret = (20, 20);
            let mut tags = AllTagsTool::new();
            tags.set_toggled((PASTE_INSERT << 20) + def as i32, None);
            tags.selected(&mut host);
            tags.reset(&mut host);
            let options = tags.options(&host);
            let variant = options.iter().find(|o| o.name == "variant").unwrap();
            assert!(variant.enabled);
            assert_eq!(variant.choices.len(), 3);
            host.tags[def].mode = placing as u8;
            assert!(tags.set_option("variant", placing, &mut host));
            assert_eq!(tags.actual_tag().mode as i32, placing);
            let values = tags.values(&host);
            let value = value_named(&values, "value0").unwrap();
            let now = parse_value(&value.text).unwrap();
            let to = if now + f64::from(d.step) <= f64::from(d.range_max) {
                now + f64::from(d.step)
            } else {
                now - f64::from(d.step)
            };
            let steps = host.s.as_ref().unwrap().history_size();
            assert!(tags.set_value("value0", &format!("{to:.6}"), &mut host, ValueEdit::Commit));
            assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
            let text = text_of(host.s.as_ref().unwrap(), host.targets[0]);
            assert!(text.contains(&format!("\\{}", d.tag)), "{text}");
        }
    }
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["A", "B"], true));
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_INSERT << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let options = tags.options(&host);
    let variant = options.iter().find(|o| o.name == "variant").unwrap();
    assert!(!variant.enabled);
}

// parity: HydraStrip.TheSwitchNamesTheValues
#[test]
fn the_switch_names_the_values() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(&["{\\blur2\\1c&H302010&}Hello"], false),
    );
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_INSERT << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let names = |t: &AllTagsTool, h: &TestHost| -> Vec<String> {
        t.values(h)
            .into_iter()
            .map(|v| {
                format!(
                    "{}={}/{}/{}{}",
                    v.name,
                    v.label,
                    v.group,
                    v.text,
                    if v.marked { "*" } else { "" }
                )
            })
            .collect()
    };
    let option = |t: &AllTagsTool, h: &TestHost, name: &str| -> ToolOption {
        t.options(h)
            .into_iter()
            .find(|o| o.name == name)
            .unwrap_or_default()
    };
    assert_eq!(names(&tags, &host), vec!["value0=Value//2*"]);
    assert_eq!(option(&tags, &host, "change").kind, ToolOptionKind::Switch);
    assert_eq!(option(&tags, &host, "change").index, 0);
    assert!(option(&tags, &host, "change").after_values);
    assert!(option(&tags, &host, "tag").searchable);
    assert_eq!(option(&tags, &host, "tag").notes[0], "\\blur");
    assert!(tags.set_option("change", 1, &mut host));
    assert_eq!(tags.mode(), PASTE_ADD);
    assert_eq!(names(&tags, &host), vec!["by0=By//0*"]);
    assert!(option(&tags, &host, "variant").name.is_empty());
    assert!(tags.set_option("change", 2, &mut host));
    assert_eq!(
        names(&tags, &host),
        vec!["start0=Start//2", "perLine0=Per line//0*"]
    );
    assert!(tags.set_option("variant", 1, &mut host));
    assert_eq!(tags.mode(), PASTE_MULTIPLY_PLUS);
    assert_eq!(names(&tags, &host), vec!["perLine0=Per line//0*"]);
    assert!(tags.set_option("change", 3, &mut host));
    assert_eq!(names(&tags, &host), vec!["from0=From//2", "to0=To//2*"]);
    assert!(tags.mark_value("from0", &mut host));
    assert!(!tags.mark_value("by0", &mut host));
    assert_eq!(names(&tags, &host), vec!["from0=From//2*", "to0=To//2"]);
    assert!(tags.set_option("tag", 7, &mut host));
    assert!(tags.set_option("change", 0, &mut host));
    let values = tags.values(&host);
    assert_eq!(values.len(), 3);
    assert_eq!(values[0].label, "R");
    assert_eq!(values[0].text, "16");
    assert_eq!(values[2].text, "48");
    assert_eq!(values[0].swatch, 0xFF10_2030);
    assert_eq!(values[1].swatch, 0);
}

// parity: HydraStrip.ThePickedLinesAreOutlinedAndNumbered
#[test]
fn the_picked_lines_are_outlined_and_numbered() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(
            &[
                "{\\pos(400,200)}One",
                "{\\pos(900,500)}Two",
                "{\\pos(1400,800)}Three",
            ],
            true,
        ),
    );
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let o = tags.overlay(&host);
    assert_eq!(o.polygons.len(), 3);
    for p in &o.polygons {
        assert_eq!(p.fill, 0);
        assert_eq!(p.border, 0xFF6F_D3FF);
        assert_eq!(p.points.len(), 4);
    }
    assert_eq!(o.texts.len(), 3);
    assert_eq!(o.texts[0].text, "1");
    assert_eq!(o.texts[2].text, "3");
    assert!(
        ((o.polygons[0].points[0].x + o.polygons[0].points[1].x) / 2.0 - 400.0 / 3.0).abs() <= 1.0
    );
    assert!((o.polygons[0].points[2].y - 200.0 / 3.0).abs() <= 1.0);
    host.targets = vec![host.targets[0]];
    tags.targets_changed(&mut host);
    let one = tags.overlay(&host);
    assert_eq!(one.polygons.len(), 1);
    assert!(one.texts.is_empty());
}

// parity: HydraStrip.ADragOrTheWheelChangesTheMarkedValue
#[test]
fn a_drag_or_the_wheel_changes_the_marked_value() {
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["{\\blur2}Hello"], false));
    host.caret = (3, 3);
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let line = host.targets[0];
    let steps = host.s.as_ref().unwrap().history_size();
    tags.pointer(
        &pointer_at(PointerKind::Press, 300, 200, PointerButton::Left, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Move, 301, 200, PointerButton::None, true),
        &mut host,
    );
    assert!(host.g.is_none());
    tags.pointer(
        &pointer_at(PointerKind::Move, 310, 200, PointerButton::None, true),
        &mut host,
    );
    assert!(host.g.is_some());
    assert_eq!(text_of(host.s.as_ref().unwrap(), line), "{\\blur2}Hello");
    assert_eq!(value_named(&tags.values(&host), "by0").unwrap().text, "5");
    let hud = tags.overlay(&host);
    assert!(!hud.texts.is_empty());
    assert_eq!(hud.texts.last().unwrap().text, "blur  0 \u{2192} 5");
    tags.pointer(
        &pointer_at(PointerKind::Release, 310, 200, PointerButton::Left, false),
        &mut host,
    );
    assert!(host.g.is_none());
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(text_of(host.s.as_ref().unwrap(), line), "{\\blur7}Hello");
    tags.pointer(
        &pointer_at(PointerKind::Press, 300, 200, PointerButton::Left, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Move, 320, 200, PointerButton::None, true),
        &mut host,
    );
    assert!(host.g.is_some());
    host.cancel_gesture();
    tags.reset(&mut host);
    tags.pointer(
        &pointer_at(PointerKind::Release, 320, 200, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(text_of(host.s.as_ref().unwrap(), line), "{\\blur7}Hello");
    let mut wheel = pointer_at(PointerKind::Wheel, 300, 200, PointerButton::None, false);
    wheel.wheel_steps = 1;
    tags.pointer(&wheel, &mut host);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 2);
    assert_eq!(text_of(host.s.as_ref().unwrap(), line), "{\\blur7.5}Hello");
    assert_eq!(value_named(&tags.values(&host), "by0").unwrap().text, "5");
    wheel.shift = true;
    wheel.wheel_steps = -1;
    tags.pointer(&wheel, &mut host);
    assert_eq!(tags.actual_tag().name, "border");
}

// parity: HydraStrip.TheLastChangeIsDoneAgainInPlaceOfItsStep
#[test]
fn the_last_change_is_done_again_in_place_of_its_step() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(&["{\\blur1}One", "{\\blur2}Two", "Three"], true),
    );
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert!(tags.last_change(&host).is_none());
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(tags.set_value("by0", "2", &mut host, ValueEdit::Commit));
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    let all = ids(host.s.as_ref().unwrap());
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[0]), "{\\blur3}One");
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[1]), "{\\blur4}Two");
    let last = tags.last_change(&host).unwrap();
    assert_eq!(last.tag, "blur");
    assert_eq!(last.change, 1);
    assert_eq!(last.lines, 3);
    assert_eq!(last.values.len(), 1);
    assert_eq!(last.values[0].text, "2");
    host.targets = vec![all[0]];
    assert!(tags.edit_last_change("by0", "5", &mut host));
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[0]), "{\\blur6}One");
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[1]), "{\\blur7}Two");
    assert_eq!(tags.last_change(&host).unwrap().values[0].text, "5");
    assert!(host.s.as_mut().unwrap().undo());
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[0]), "{\\blur1}One");
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[1]), "{\\blur2}Two");
    assert!(!tags.edit_last_change("by0", "1", &mut host));
    assert!(tags.last_change(&host).is_none());
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[0]), "{\\blur1}One");
}

// parity: HydraStrip.TheCardKeepsTheLinesAndValuesOfItsChange
#[test]
fn the_card_keeps_the_lines_and_values_of_its_change() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(&["{\\blur1}One", "{\\blur2}Two", "{\\blur1}Three"], true),
    );
    let all = ids(host.s.as_ref().unwrap());
    host.hidden.insert(all[1]);
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert!(tags.set_value("by0", "2", &mut host, ValueEdit::Commit));
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[1]), "{\\blur2}Two");
    assert_eq!(tags.last_change(&host).unwrap().lines, 2);
    host.hidden.clear();
    assert!(tags.edit_last_change("by0", "5", &mut host));
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[0]), "{\\blur6}One");
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[1]), "{\\blur2}Two");
    assert_eq!(text_of(host.s.as_ref().unwrap(), all[2]), "{\\blur6}Three");

    let mut other = TestHost::default();
    set_up(
        &mut other,
        &hydra_case(&["{\\blur1}One", "{\\blur1}Two"], true),
    );
    other.caret = (3, 3);
    let mut gradient = AllTagsTool::new();
    gradient.set_toggled(PASTE_GRADIENT_LINE_DECREASE << 20, None);
    gradient.selected(&mut other);
    gradient.reset(&mut other);
    assert!(gradient.set_value("to0", "5", &mut other, ValueEdit::Commit));
    let last = gradient.last_change(&other).unwrap();
    let from = value_named(&last.values, "from0").unwrap();
    assert_eq!(from.text, "1");
}

// parity: HydraStrip.OtherChangesCloseTheCard
#[test]
fn other_changes_close_the_card() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(&["{\\fad(100,200)\\blur1}Hello"], false),
    );
    host.caret = (3, 3);
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_INSERT << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert!(tags.set_value("value0", "3", &mut host, ValueEdit::Commit));
    assert!(tags.last_change(&host).is_some());
    host.tags[0].mode = 1;
    assert!(tags.set_option("variant", 1, &mut host));
    assert!(tags.last_change(&host).is_none());
    assert!(tags.set_option("change", 1, &mut host));
    assert!(tags.set_value("by0", "2", &mut host, ValueEdit::Commit));
    assert_eq!(value_named(&tags.values(&host), "by0").unwrap().text, "2");
    assert!(tags.set_option("change", 0, &mut host));
    assert!(tags.set_option("change", 1, &mut host));
    assert_eq!(value_named(&tags.values(&host), "by0").unwrap().text, "0");
    assert!(tags.set_value("by0", "2", &mut host, ValueEdit::Commit));
    assert!(tags.last_change(&host).is_some());
    let names: Vec<String> = host.tags.iter().map(|t| t.name.clone()).collect();
    host.tags[0].name = "soft edge".to_owned();
    tags.definitions_changed(&names, &mut host, true);
    assert!(tags.last_change(&host).is_none());
    assert_eq!(value_named(&tags.values(&host), "by0").unwrap().text, "0");
    assert!(tags.set_option("tag", 10, &mut host));
    assert!(tags.set_option("change", 1, &mut host));
    host.caret = (3, 3);
    tags.reset(&mut host);
    assert!(tags.set_value("by0", "10", &mut host, ValueEdit::Commit));
    assert!(tags.last_change(&host).is_some());
    let key = Key {
        key: b',' as i32,
        control: true,
        ..Key::default()
    };
    assert!(tags.key(&key, &mut host));
    assert!(tags.last_change(&host).is_none());
}

// parity: HydraStrip.TheCardStaysWithItsTab
#[test]
fn the_card_stays_with_its_tab() {
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["{\\blur1}One"], false));
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert!(tags.set_value("by0", "2", &mut host, ValueEdit::Commit));
    assert!(tags.last_change(&host).is_some());
    let first = host.s.take().unwrap();
    let revision = first.revision();
    let first_active = first.selection().active;
    set_up(&mut host, &hydra_case(&["{\\blur1}One"], false));
    let id0 = ids(host.s.as_ref().unwrap())[0];
    let rev = host.s.as_ref().unwrap().revision();
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .run(Command::new(
                "other",
                rev,
                BTreeSet::from([id0]),
                false,
                move |d| {
                    let mut l = (**d.line(id0).unwrap()).clone();
                    l.text = b"{\\blur9}One".to_vec();
                    d.replace_line(SharedLine::new(l))
                }
            ))
            .is_ok()
    );
    assert_eq!(host.s.as_ref().unwrap().revision(), revision);
    assert_eq!(host.active_line(), first_active);
    assert!(!tags.edit_last_change("by0", "5", &mut host));
    assert_eq!(text_of(host.s.as_ref().unwrap(), id0), "{\\blur9}One");
    assert!(tags.last_change(&host).is_none());
    drop(first);
}

// parity: HydraStrip.ADragStartsOnThePictureOnly
#[test]
fn a_drag_starts_on_the_picture_only() {
    let mut host = TestHost::default();
    let mut c = hydra_case(&["{\\blur2}Hello"], false);
    c.client_h = 520;
    set_up(&mut host, &c);
    assert!(host.v.video_rect().top > 20);
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    tags.pointer(
        &pointer_at(PointerKind::Press, 300, 10, PointerButton::Left, true),
        &mut host,
    );
    tags.pointer(
        &pointer_at(PointerKind::Move, 340, 10, PointerButton::None, true),
        &mut host,
    );
    assert!(host.g.is_none());
    tags.pointer(
        &pointer_at(PointerKind::Release, 340, 10, PointerButton::Left, false),
        &mut host,
    );
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
}

// parity: HydraStrip.AMovingLineIsOutlinedWhereItIs
#[test]
fn a_moving_line_is_outlined_where_it_is() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(&["{\\move(300,300,1500,300)}Moving"], false),
    );
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let o = tags.overlay(&host);
    assert_eq!(o.polygons.len(), 1);
    assert!(
        ((o.polygons[0].points[0].x + o.polygons[0].points[1].x) / 2.0 - 900.0 / 3.0).abs() <= 1.0
    );
}

// parity: HydraStrip.AnOverflowingDrawingIsOutlined
#[test]
fn an_overflowing_drawing_is_outlined() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(
            &[
                "{\\p1}m 0 0 b 1e38 0 0 1 0 1",
                "{\\p1}m 0 0 b 1e30 0 0 1 0 1",
            ],
            true,
        ),
    );
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let o = tags.overlay(&host);
    assert!(o.polygons.len() <= 2);
}

// parity: HydraStrip.ADragOnOneLineWritesItsLastValueOnce
#[test]
fn a_drag_on_one_line_writes_its_last_value_once() {
    for (mode, name) in [
        (PASTE_ADD, "by0"),
        (PASTE_INSERT, "value0"),
        (PASTE_GRADIENT_TEXT_INCREASE, "to0"),
        (PASTE_GRADIENT_TEXT_DECREASE, "from0"),
    ] {
        let fresh = |host: &mut TestHost, tags: &mut AllTagsTool| {
            set_up(host, &hydra_case(&["{\\blur2}Hello there"], false));
            host.caret = (3, 3);
            tags.set_toggled(mode << 20, None);
            tags.selected(host);
            tags.reset(host);
        };
        let mut dragged = TestHost::default();
        let mut drag = AllTagsTool::new();
        fresh(&mut dragged, &mut drag);
        assert!(drag.mark_value(name, &mut dragged));
        drag.pointer(
            &pointer_at(PointerKind::Press, 300, 200, PointerButton::Left, true),
            &mut dragged,
        );
        for x in [306, 312, 318] {
            drag.pointer(
                &pointer_at(PointerKind::Move, x, 200, PointerButton::None, true),
                &mut dragged,
            );
        }
        let shown = drag.values(&dragged);
        let last = value_named(&shown, name).unwrap().text.clone();
        drag.pointer(
            &pointer_at(PointerKind::Release, 318, 200, PointerButton::Left, false),
            &mut dragged,
        );
        let mut scrubbed = TestHost::default();
        let mut scrub = AllTagsTool::new();
        fresh(&mut scrubbed, &mut scrub);
        for v in ["1", "3"] {
            assert!(scrub.set_value(name, v, &mut scrubbed, ValueEdit::Sample));
        }
        assert!(scrub.set_value(name, &last, &mut scrubbed, ValueEdit::Commit));
        let mut typed = TestHost::default();
        let mut type_tool = AllTagsTool::new();
        fresh(&mut typed, &mut type_tool);
        assert!(type_tool.set_value(name, &last, &mut typed, ValueEdit::Commit));
        let want = text_of(typed.s.as_ref().unwrap(), typed.targets[0]);
        assert_eq!(
            text_of(dragged.s.as_ref().unwrap(), dragged.targets[0]),
            want,
            "mode {mode}"
        );
        assert_eq!(
            text_of(scrubbed.s.as_ref().unwrap(), scrubbed.targets[0]),
            want,
            "mode {mode}"
        );
    }
}

// parity: HydraStrip.NoVideoNoChange
#[test]
fn no_video_no_change() {
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["{\\blur2}Hello"], false));
    host.no_video = true;
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_INSERT << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(!tags.set_value("value0", "5", &mut host, ValueEdit::Commit));
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), host.targets[0]),
        "{\\blur2}Hello"
    );
}

// parity: HydraStrip.TheOutlinesFollowWhatIsEditedAndShown
#[test]
fn the_outlines_follow_what_is_edited_and_shown() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(
            &[
                "{\\pos(400,200)}One",
                "{\\pos(900,500)}Two",
                "{\\pos(1400,800)}Three",
            ],
            true,
        ),
    );
    let all = ids(host.s.as_ref().unwrap());
    host.hidden.insert(all[1]);
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    let o = tags.overlay(&host);
    assert_eq!(o.polygons.len(), 2);
    assert_eq!(o.texts.len(), 2);
    assert_eq!(o.texts[1].text, "2");
    assert!(
        ((o.polygons[1].points[0].x + o.polygons[1].points[1].x) / 2.0 - 1400.0 / 3.0).abs() <= 1.0
    );
    assert!(
        host.s
            .as_mut()
            .unwrap()
            .edit_draft_text(all[0], b"{\\pos(600,200)}One".to_vec())
    );
    let moved = tags.overlay(&host);
    assert_eq!(moved.polygons.len(), 2);
    assert!(
        ((moved.polygons[0].points[0].x + moved.polygons[0].points[1].x) / 2.0 - 600.0 / 3.0).abs()
            <= 1.0
    );
}

// parity: HydraStrip.ABlockedLineTakesNoValue
#[test]
fn a_blocked_line_takes_no_value() {
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["{\\blur2}Hello"], false));
    let mut tags = AllTagsTool::new();
    tags.set_toggled(PASTE_ADD << 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert!(tags.set_value("by0", "1", &mut host, ValueEdit::Commit));
    assert!(tags.last_change(&host).is_some());
    host.time = 5000;
    let steps = host.s.as_ref().unwrap().history_size();
    assert!(!tags.set_value("by0", "2", &mut host, ValueEdit::Sample));
    assert!(!tags.set_value("by0", "2", &mut host, ValueEdit::Commit));
    assert!(!tags.edit_last_change("by0", "4", &mut host));
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), host.targets[0]),
        "{\\blur3}Hello"
    );
}

// parity: HydraStrip.ADragsOutlineFollowsItsPreview
#[test]
fn a_drags_outline_follows_its_preview() {
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["{\\pos(900,500)}Hello"], false));
    let mut tags = AllTagsTool::new();
    tags.set_toggled((PASTE_ADD << 20) + 20, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert_eq!(tags.actual_tag().tag, "pos");
    assert!(tags.mark_value("by0", &mut host));
    let centre = |t: &AllTagsTool, h: &TestHost| {
        let o = t.overlay(h);
        assert!(!o.polygons.is_empty());
        (o.polygons[0].points[0].x + o.polygons[0].points[1].x) / 2.0
    };
    assert!((centre(&tags, &host) - 900.0 / 3.0).abs() <= 1.0);
    assert!(tags.set_value("by0", "300", &mut host, ValueEdit::Sample));
    assert!(host.g.is_some());
    assert!((centre(&tags, &host) - 1200.0 / 3.0).abs() <= 1.0);
    host.cancel_gesture();
    tags.reset(&mut host);
    assert!((centre(&tags, &host) - 900.0 / 3.0).abs() <= 1.0);
}

// parity: HydraStrip.TheTimeKeySetsTheValue
#[test]
fn the_time_key_sets_the_value() {
    let mut host = TestHost::default();
    set_up(&mut host, &hydra_case(&["{\\fad(100,200)}Hello"], false));
    host.caret = (3, 3);
    let mut tags = AllTagsTool::new();
    tags.set_toggled((PASTE_ADD << 20) + 10, None);
    tags.selected(&mut host);
    tags.reset(&mut host);
    assert_eq!(tags.actual_tag().tag, "fad");
    let steps = host.s.as_ref().unwrap().history_size();
    let key = Key {
        key: b',' as i32,
        control: true,
        ..Key::default()
    };
    assert!(tags.key(&key, &mut host));
    assert_eq!(host.bells, 0);
    assert_eq!(host.s.as_ref().unwrap().history_size(), steps + 1);
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), host.targets[0]),
        "{\\fad(500,200)}Hello"
    );
}

struct Departure {
    case_name: &'static str,
    step: usize,
    lines: &'static [(usize, usize, &'static str)],
    sent: Option<&'static [&'static str]>,
    editor: bool,
    handles: bool,
}

const DEPARTURES: [Departure; 13] = [
    Departure {
        case_name: "shift-clips",
        step: 1,
        lines: &[],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-clips",
        step: 2,
        lines: &[
            (
                0,
                0,
                "{\\clip(2,m 206 218 l 406 218 b 456 268 456 368 406 418 s 306 468 256 468 206 418 c)}Scaled",
            ),
            (
                1,
                0,
                "{\\clip(m 13 19 l 23 19 23 29){\\iclip(4,12,33,50)}Two clips",
            ),
            (
                2,
                0,
                "{\\clip(3,9,1923,1089)\\clip(m 0 0 l 5 5)}Rect then vector",
            ),
        ],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-drawing",
        step: 4,
        lines: &[(
            1,
            0,
            "{\\an5\\pos(900,500)\\fscx200\\org(800,400)\\frz30\\p2}m -15 -96 b 85 -96 185 4 185 104 s 85 204 -15 104 -15 4 c{\\p0}",
        )],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-drawing",
        step: 5,
        lines: &[(
            1,
            0,
            "{\\an5\\pos(900,500)\\fscx200\\org(800,400)\\frz30\\p2}m -15 -96 b 85 -96 185 4 185 104 s 85 204 -15 104 -15 4 c{\\p0}",
        )],
        sent: None,
        editor: false,
        handles: false,
    },
    Departure {
        case_name: "shift-drawing",
        step: 6,
        lines: &[(
            1,
            0,
            "{\\an5\\pos(900,500)\\fscx200\\org(800,400)\\frz30\\p2}m -15 -96 b 85 -96 185 4 185 104 s 85 204 -15 104 -15 4 c{\\p0}",
        )],
        sent: None,
        editor: false,
        handles: false,
    },
    Departure {
        case_name: "shift-no-move-click",
        step: 0,
        lines: &[(0, 0, "{\\pos(960.5,540.125)\\clip(m 1.5 2 l 3 4)}Hello")],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-nothing",
        step: 3,
        lines: &[(1, 0, "{\\pos(abc,14)\\move(13,14)}Odd")],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-tlmode",
        step: 1,
        lines: &[
            (0, 1, "{\\pos(930,530)}Translation"),
            (1, 0, "{\\pos(60,60)}Only original"),
        ],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-zoomed",
        step: 1,
        lines: &[(
            0,
            0,
            "{\\pos(412,312)\\clip(m 312 312 l 512 312 512 512)\\an7\\p1}m 0 0 l 10 10{\\p0}",
        )],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-zoomed",
        step: 2,
        lines: &[(
            0,
            0,
            "{\\pos(412.04,312)\\clip(m 312.04 312 l 512.04 312 512.04 512)\\an7\\p1}m 0 0 l 10 10{\\p0}",
        )],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "shift-zoomed",
        step: 3,
        lines: &[(
            0,
            0,
            "{\\pos(412.04,312)\\clip(m 312.04 312 l 512.04 312 512.04 512)\\an7\\p1}m 0 0 l 10 10{\\p0}",
        )],
        sent: None,
        editor: false,
        handles: true,
    },
    Departure {
        case_name: "tags-gradient-text",
        step: 2,
        lines: &[(
            0,
            0,
            "{\\blur12.1}\\hA{\\blur9.6}b {\\blur6.9}c{\\i1\\blur4.4}d\\N{\\blur1.9}e\\h",
        )],
        sent: None,
        editor: true,
        handles: false,
    },
    Departure {
        case_name: "tags-wheel-colour",
        step: 0,
        lines: &[],
        sent: Some(&["47"]),
        editor: false,
        handles: false,
    },
];

fn departure_for(case_name: &str, step: usize) -> Option<&'static Departure> {
    DEPARTURES
        .iter()
        .find(|d| d.case_name == case_name && d.step == step)
}

enum T6Tool {
    Shifter(Box<PositionShifterTool>),
    AllTags(Box<AllTagsTool>),
}

impl T6Tool {
    fn as_tool(&self) -> &dyn VisualTool {
        match self {
            Self::Shifter(t) => t.as_ref(),
            Self::AllTags(t) => t.as_ref(),
        }
    }

    fn as_tool_mut(&mut self) -> &mut dyn VisualTool {
        match self {
            Self::Shifter(t) => t.as_mut(),
            Self::AllTags(t) => t.as_mut(),
        }
    }
}

// parity: VisualCapture.ReplaysTheLegacyT6Probe
#[test]
fn replays_the_legacy_t6_probe() {
    let observations = read_observations();
    let cases = read_cases();
    assert_eq!(cases.len(), observations.len());
    let mut states = 0;
    let mut drawings = 0;
    for c in &cases {
        let steps = observations
            .get(&c.name)
            .unwrap_or_else(|| panic!("missing observations for {}", c.name));
        let mut host = TestHost::default();
        set_up(&mut host, c);
        if !c.lines.is_empty() {
            assert_eq!(host.v.video_rect(), c.rect, "{}", c.name);
            assert_eq!(host.v.zoom_move(), c.zoom_move, "{}", c.name);
            assert_eq!(host.v.zoom_scale(), c.zoom_scale, "{}", c.name);
        }
        let mut tool: Option<T6Tool> = None;
        let mut files: BTreeMap<String, String> = BTreeMap::new();
        let mut config = "/probe".to_owned();
        let mut drawn: Option<Overlay> = None;
        let mut active = c.active;
        let mut caret = (c.caret_from, c.caret_to);
        let explicit_selection = !c.select.is_empty();
        let mut step = 0usize;
        let all = ids(host.s.as_ref().unwrap());
        for op in &c.ops {
            let mut tokens = op.split_whitespace();
            let kind = tokens.next().unwrap();
            if kind == "config" {
                config = tokens.next().unwrap().to_owned();
            } else if kind == "file" {
                let space = op.find(' ').unwrap();
                let bar = op.find('|').unwrap();
                let content = op[bar + 1..].replace("\\n", "\n");
                files.insert(op[space + 1..bar].to_owned(), content);
            } else if kind == "loadtags" {
                let path = format!("{config}/Config/AllTagsSettings.txt");
                let text = files
                    .get(&path)
                    .map(|s| s.strip_prefix('\u{FEFF}').unwrap_or(s))
                    .unwrap_or("");
                let mut write_defaults = false;
                host.tags = parse_all_tags(text, Some(&mut write_defaults));
                if write_defaults {
                    files.insert(path, format!("\u{FEFF}{}", default_all_tags_text()));
                }
            } else if kind == "tagset" {
                let index: usize = tokens.next().unwrap().parse().unwrap();
                let field = tokens.next().unwrap();
                let mut parts = op.splitn(4, char::is_whitespace);
                let _ = parts.next();
                let _ = parts.next();
                let _ = parts.next();
                let value = parts.next().unwrap_or("").trim_start();
                let t = &mut host.tags[index];
                let d: f64 = value.parse().unwrap_or(0.0);
                match field {
                    "name" => t.name = value.to_owned(),
                    "value" => t.values[0] = d as f32,
                    "step" => t.step = d as f32,
                    "count" => t.num_of_values = d as u8,
                    _ => {}
                }
            } else if kind == "savetags" {
                files.insert(
                    format!("{config}/Config/AllTagsSettings.txt"),
                    format!("\u{FEFF}{}", write_all_tags(&host.tags)),
                );
            } else if kind == "tool" {
                let name = tokens.next().unwrap();
                let bits: i32 = tokens.next().unwrap().parse().unwrap();
                let mut t = if name == "moveall" {
                    let mut s = PositionShifterTool::new();
                    s.set_toggled(bits, None);
                    T6Tool::Shifter(Box::new(s))
                } else {
                    let mut a = AllTagsTool::new();
                    a.set_legacy_sliders(true);
                    a.set_toggled(bits, None);
                    T6Tool::AllTags(Box::new(a))
                };
                t.as_tool_mut().selected(&mut host);
                t.as_tool_mut().reset(&mut host);
                tool = Some(t);
            } else if kind == "option" {
                let bits: i32 = tokens.next().unwrap().parse().unwrap();
                let t = tool.as_mut().unwrap();
                match t {
                    T6Tool::Shifter(s) => s.set_toggled(bits, Some(&mut host)),
                    T6Tool::AllTags(a) => a.set_toggled(bits, Some(&mut host)),
                }
                flush_host_reset(t.as_tool_mut(), &mut host);
            } else if kind == "active" {
                active = tokens.next().unwrap().parse().unwrap();
                let id = all[active];
                host.s.as_mut().unwrap().set_selection(Selection {
                    active: Some(id),
                    selected: BTreeSet::from([id]),
                    anchor: Some(id),
                    extent: None,
                });
                if !explicit_selection {
                    host.targets = vec![id];
                }
            } else if kind == "caret" {
                caret = (
                    tokens.next().unwrap().parse().unwrap(),
                    tokens.next().unwrap().parse().unwrap(),
                );
            } else if kind == "time" {
                host.time = tokens.next().unwrap().parse().unwrap();
            } else if kind == "state-video" {
                host.no_video = tokens.next().unwrap() == "none";
            } else if kind == "setvisual" {
                host.caret = caret;
                tool.as_mut().unwrap().as_tool_mut().reset(&mut host);
            } else if matches!(kind, "press" | "move" | "release" | "wheel" | "leave") {
                let rest = op.split_once(' ').unwrap().1;
                let t = tool.as_mut().unwrap();
                t.as_tool_mut().pointer(&pointer_of(kind, rest), &mut host);
                flush_host_reset(t.as_tool_mut(), &mut host);
            } else if kind == "dclick" {
                let rest = op.split_once(' ').unwrap().1;
                let mut p = pointer_of("press", rest);
                p.button = PointerButton::Left;
                p.left_down = true;
                let t = tool.as_mut().unwrap();
                t.as_tool_mut().pointer(&p, &mut host);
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
                drawn = Some(tool.as_ref().unwrap().as_tool().overlay(&host));
            } else if kind == "state" {
                assert!(step < steps.len(), "{} step {step}", c.name);
                let o = &steps[step];
                step += 1;
                states += 1;
                let ctx = format!("{} step {}", c.name, step - 1);
                let departure = departure_for(&c.name, step - 1);
                let lines = o["lines"].as_array().unwrap();
                assert_eq!(lines.len(), all.len(), "{ctx}");
                for (i, &id) in all.iter().enumerate() {
                    let l = lines[i].as_array().unwrap();
                    let mut expected = [
                        l[0].as_str().unwrap().to_owned(),
                        l[1].as_str().unwrap().to_owned(),
                    ];
                    if let Some(d) = departure {
                        for &(index, field, value) in d.lines {
                            if index == i {
                                assert_ne!(value, expected[field], "{ctx} old evidence line {i}");
                                expected[field] = value.to_owned();
                            }
                        }
                    }
                    let cur = line_of(host.s.as_ref().unwrap(), id);
                    assert_eq!(
                        String::from_utf8_lossy(&cur.text),
                        expected[0],
                        "{ctx} line {i}"
                    );
                    assert_eq!(
                        String::from_utf8_lossy(&cur.translation),
                        expected[1],
                        "{ctx} line {i}"
                    );
                }
                assert_eq!(host.history, json_strings(&o["history"], true), "{ctx}");
                if let Some(d) = departure
                    && let Some(dep_sent) = d.sent
                {
                    let want: Vec<String> = dep_sent.iter().map(|s| (*s).to_owned()).collect();
                    assert_ne!(want, json_strings(&o["sent"], true), "{ctx} old evidence");
                    assert_eq!(host.sent, want, "{ctx}");
                } else {
                    assert_eq!(host.sent, json_strings(&o["sent"], true), "{ctx}");
                }
                assert_eq!(host.logged, json_strings(&o["log"], false), "{ctx}");
                if let Some(obs_tags) = o["tags"].as_array()
                    && !obs_tags.is_empty()
                {
                    expect_tags(&host.tags, obs_tags);
                }
                if let Some(obs_files) = o["files"].as_array() {
                    for file in obs_files {
                        let pf = file.as_array().unwrap();
                        let path = pf[0].as_str().unwrap();
                        assert!(files.contains_key(path), "{ctx} missing file {path}");
                        assert_eq!(files[path], pf[1].as_str().unwrap(), "{ctx} file {path}");
                    }
                }
                if let Some(ref t) = tool {
                    match t {
                        T6Tool::Shifter(m) if !departure.is_some_and(|d| d.handles) => {
                            let elems = o["elems"].as_array().unwrap();
                            assert_eq!(m.elements().len(), elems.len(), "{ctx}");
                            for (i, (mine, e)) in m.elements().iter().zip(elems.iter()).enumerate()
                            {
                                assert_eq!(
                                    mine.kind as i64,
                                    e["type"].as_i64().unwrap(),
                                    "{ctx} elem {i}"
                                );
                                assert_eq!(mine.elem, json_pair(&e["elem"]), "{ctx} elem {i}");
                                assert_eq!(
                                    mine.points.is_some(),
                                    e.get("points").is_some(),
                                    "{ctx} elem {i}"
                                );
                                if let Some(ref my_pts) = mine.points {
                                    let pts = e["points"].as_array().unwrap();
                                    assert_eq!(my_pts.len(), pts.len(), "{ctx} elem {i}");
                                    for (p, (mp, op)) in my_pts.iter().zip(pts.iter()).enumerate() {
                                        let pt = op.as_array().unwrap();
                                        assert_eq!(mp.x, json_f32(&pt[0]), "{ctx} elem {i} pt {p}");
                                        assert_eq!(mp.y, json_f32(&pt[1]), "{ctx} elem {i} pt {p}");
                                        assert_eq!(
                                            mp.kind,
                                            pt[2].as_str().unwrap(),
                                            "{ctx} elem {i} pt {p}"
                                        );
                                        assert_eq!(
                                            mp.start,
                                            pt[3].as_bool().unwrap(),
                                            "{ctx} elem {i} pt {p}"
                                        );
                                    }
                                }
                            }
                            assert_eq!(
                                m.num_elem() as i64,
                                o["numElem"].as_i64().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                m.selected_tags() as i64,
                                o["selectedTags"].as_i64().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(m.from(), json_pair(&o["from"]), "{ctx}");
                            assert_eq!(m.before_move(), json_pair(&o["beforeMove"]), "{ctx}");
                            assert_eq!(m.drawing_pos(), json_pair(&o["drawingPos"]), "{ctx}");
                            assert_eq!(
                                m.drawing_original_pos(),
                                json_pair(&o["drawingOriginalPos"]),
                                "{ctx}"
                            );
                            assert_eq!(m.drawing_scale(), json_pair(&o["drawingScale"]), "{ctx}");
                            assert_eq!(m.scale(), json_pair(&o["scale"]), "{ctx}");
                            assert_eq!(
                                m.vector_clip_scale(),
                                json_f32(&o["vectorClipScale"]),
                                "{ctx}"
                            );
                            let mv = o["moveValues"].as_array().unwrap();
                            let count = mv[6].as_i64().unwrap() as usize;
                            for (i, item) in mv.iter().enumerate().take(7) {
                                if i >= 4 || i < count {
                                    assert_eq!(
                                        m.move_values()[i],
                                        item.as_f64().unwrap(),
                                        "{ctx} moveValues {i}"
                                    );
                                }
                            }
                        }
                        T6Tool::Shifter(_) => {}
                        T6Tool::AllTags(a) => {
                            let several =
                                !(host.targets.len() == 1 && host.targets[0] == all[active]);
                            let caret_json = o["caret"].as_array().unwrap();
                            let legacy_caret = (
                                caret_json[0].as_i64().unwrap() as isize,
                                caret_json[1].as_i64().unwrap() as isize,
                            );
                            if !several {
                                let line = line_of(host.s.as_ref().unwrap(), all[active]);
                                let tl = c.tl && !line.translation.is_empty();
                                let mut editor = String::from_utf8_lossy(if tl {
                                    &line.translation
                                } else {
                                    &line.text
                                })
                                .into_owned();
                                if let Some(g) = host.g.as_ref()
                                    && let Some(staged) = g.staged(all[active], tl)
                                {
                                    editor = String::from_utf8_lossy(staged).into_owned();
                                }
                                if let Some(d) = departure
                                    && d.editor
                                {
                                    assert_ne!(
                                        editor,
                                        o["editor"].as_str().unwrap(),
                                        "{ctx} old evidence"
                                    );
                                    assert_eq!(editor, d.lines[0].2, "{ctx}");
                                } else {
                                    assert_eq!(editor, o["editor"].as_str().unwrap(), "{ctx}");
                                }
                                assert_eq!(a.editor_caret(), legacy_caret, "{ctx} caret");
                            }
                            expect_tags(
                                std::slice::from_ref(a.actual_tag()),
                                o["actualTag"].as_array().unwrap(),
                            );
                            assert_eq!(
                                a.current_tag() as i64,
                                o["currentTag"].as_i64().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(a.mode() as i64, o["mode"].as_i64().unwrap(), "{ctx}");
                            assert_eq!(
                                a.tag_kind() as i64,
                                o["tagMode"].as_i64().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.multiply_counter(),
                                json_f32(&o["multiplyCounter"]),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.slider_position_y() as i64,
                                o["sliderPositionY"].as_i64().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.slider_position_diff() as i64,
                                o["sliderPositionDiff"].as_i64().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.right_holding(),
                                o["rholding"].as_bool().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.selected_tag(),
                                o["selectedTag"].as_str().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.float_format(),
                                o["floatFormat"].as_str().unwrap(),
                                "{ctx}"
                            );
                            assert_eq!(
                                a.replace_tags_in_cursor_position(),
                                o["inCursor"].as_bool().unwrap(),
                                "{ctx}"
                            );
                            let sliders = o["sliders"].as_array().unwrap();
                            for (i, s) in sliders.iter().enumerate().take(4) {
                                let mine = &a.sliders()[i];
                                assert_eq!(
                                    mine.thumb_value,
                                    json_f32(&s["thumb"]),
                                    "{ctx} slider {i}"
                                );
                                assert_eq!(
                                    mine.first_thumb_value,
                                    json_f32(&s["first"]),
                                    "{ctx} slider {i}"
                                );
                                assert_eq!(
                                    mine.last_thumb_value,
                                    json_f32(&s["last"]),
                                    "{ctx} slider {i}"
                                );
                                let r = s["rect"].as_array().unwrap();
                                assert_eq!(mine.left, json_f32(&r[0]), "{ctx} slider {i}");
                                assert_eq!(mine.top, json_f32(&r[1]), "{ctx} slider {i}");
                                assert_eq!(mine.right, json_f32(&r[2]), "{ctx} slider {i}");
                                assert_eq!(mine.bottom, json_f32(&r[3]), "{ctx} slider {i}");
                                assert_eq!(
                                    PointF::new(mine.x, mine.y),
                                    json_pair(&s["at"]),
                                    "{ctx} slider {i}"
                                );
                                assert_eq!(
                                    mine.thumb_state as i64,
                                    s["thumbState"].as_i64().unwrap(),
                                    "{ctx} slider {i}"
                                );
                                assert_eq!(
                                    mine.on_thumb,
                                    s["onThumb"].as_bool().unwrap(),
                                    "{ctx} slider {i}"
                                );
                                assert_eq!(
                                    mine.on_slider,
                                    s["onSlider"].as_bool().unwrap(),
                                    "{ctx} slider {i}"
                                );
                                assert_eq!(
                                    mine.holding,
                                    s["holding"].as_bool().unwrap(),
                                    "{ctx} slider {i}"
                                );
                            }
                            let toggled = o["itemToggled"].as_array().unwrap();
                            if !toggled.is_empty() {
                                let last = toggled.last().unwrap().as_i64().unwrap() as i32;
                                let count = host.tags.len() as i32;
                                let mut selection = (last << 12) >> 12;
                                if selection < 0 {
                                    selection = count - 1;
                                } else if selection >= count {
                                    selection = 0;
                                }
                                assert_eq!(a.toggled() & 0xFFFFF, selection, "{ctx}");
                            }
                        }
                    }
                }
                if let Some(d) = drawn.take() {
                    drawings += 1;
                    expect_drawing(&d, o["drawn"].as_array().unwrap(), &host, &ctx);
                } else {
                    assert!(o["drawn"].as_array().unwrap().is_empty(), "{ctx}");
                }
            }
        }
        assert_eq!(step, steps.len(), "{}", c.name);
    }
    assert!(states > 140);
    assert!(drawings > 30);
}

// parity: AllTagsEdition.EveryAdvancedOptionRoundTripsThroughTheFile
#[test]
fn every_advanced_option_round_trips_through_the_file() {
    let mut edition = AllTagsEdition::new(default_all_tags(), 0);
    edition.add_tag(Tier::Mine);
    assert_eq!(edition.set_name("glow edge", None), AllTagsCheck::Ok);
    assert_eq!(edition.set_tag("\\be"), AllTagsCheck::Ok);
    assert_eq!(
        edition.set_number(AllTagsNumber::Min, "-20,5", None),
        AllTagsCheck::Ok
    );
    assert_eq!(
        edition.set_number(AllTagsNumber::Max, "300", None),
        AllTagsCheck::Ok
    );
    assert_eq!(
        edition.set_number(AllTagsNumber::Step, "0.25", None),
        AllTagsCheck::Ok
    );
    assert_eq!(
        edition.set_number(AllTagsNumber::Digits, "3", None),
        AllTagsCheck::Ok
    );
    edition.set_count(4);
    for (field, text) in [
        (AllTagsNumber::Value0, "1.5"),
        (AllTagsNumber::Value1, "-2"),
        (AllTagsNumber::Value2, "3.75"),
        (AllTagsNumber::Value3, "4"),
    ] {
        assert_eq!(edition.set_number(field, text, None), AllTagsCheck::Ok);
    }
    edition.set_change_option(PASTE_GRADIENT_LINE_INCREASE);
    edition.set_placing(2);
    let edited = edition.current();
    assert_eq!(edited.range_min, -20.5);
    assert_eq!(edited.range_max, 300.0);
    assert_eq!(edited.step, 0.25);
    assert_eq!(edited.digits_after_dot, 3);
    assert_eq!(edited.num_of_values, 4);
    assert_eq!(edited.values, [1.5, -2.0, 3.75, 4.0]);
    assert_eq!(edited.tag_mode, PASTE_GRADIENT_LINE_INCREASE);
    assert_eq!(edited.mode, 2);

    let text = write_all_tags(&edition.usable());
    assert!(text.starts_with("HYDRA2.0\nTag: blur, blur, "));
    assert!(
        text.ends_with(
            "Tag: glow edge, be, -20.500000, 300.000000, 1.500000, 0.250000, 3, 2, 6, -2.000000, 3.750000, 4.000000\n"
        ),
        "{text}"
    );
    let mut write = true;
    assert_eq!(parse_all_tags(&text, Some(&mut write)), edition.usable());
    assert!(!write);
    assert_eq!(
        write_all_tags(&parse_all_tags(&write_all_tags(&default_all_tags()), None)),
        write_all_tags(&default_all_tags())
    );
}
