use std::cell::Cell;
use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId, SharedLine};
use hikari_visual_tools::{
    AllTagsCheck, AllTagsEdition, AllTagsNumber, AllTagsSetting, AllTagsStep, AllTagsTool, Family,
    Gesture, HandleColours, LegacyTimebase, MoveTool, PointF, Pointer, PointerButton, PointerKind,
    PointerShape, PositionShifterTool, PositionTool, RotationZTool, SourceGeometry, Tier,
    ToolNotice, ToolValue, ValueEdit, VideoView, VisualHost, VisualTool,
    all_tags_paste_mode::*,
    all_tags_set_preview, default_all_tags,
    drawing::drawing_tags,
    family_info, shift_kind,
    tools::{Key, keys},
    transform::{TagFind, change_clip_rotation_z},
};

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

#[derive(Clone, Default)]
struct Case {
    client_w: i32,
    client_h: i32,
    panel: i32,
    frame: SourceGeometry,
    view_zoom: Vec<String>,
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
                    updated.set_translation(translations[i].as_bytes().to_vec());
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

#[test]
fn tag_searches_pass_over_text_that_is_not_ascii() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(
            &["สวัสดี{\\pos(960,540)\\org(960,540)}ชาวโลก 🎉{\\fnฟอนต์}日本語"],
            false,
        ),
    );
    let mut shifter = PositionShifterTool::new();
    shifter.set_toggled(shift_kind::POSITION | shift_kind::ORIGIN, None);
    shifter.selected(&mut host);
    shifter.reset(&mut host);
    let mut at = |kind, x, button, left| {
        shifter.pointer(&pointer_at(kind, x, 180, button, left), &mut host);
    };
    at(PointerKind::Press, 320, PointerButton::Left, true);
    at(PointerKind::Move, 330, PointerButton::None, true);
    at(PointerKind::Release, 330, PointerButton::Left, false);
    let line = ids(host.s.as_ref().unwrap())[0];
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), line),
        "สวัสดี{\\pos(990,540)\\org(990,540)}ชาวโลก 🎉{\\fnฟอนต์}日本語"
    );

    let drawn = drawing_tags::put_drawing(
        "{\\fnฟอนต์ไทย}สวัสดี".to_owned(),
        "m 0 0 l 10 0 10 10",
        PointF::new(5.0, 6.0),
        7,
        None,
    );
    assert!(drawn.text.contains("\\fnฟอนต์ไทย"), "{}", drawn.text);
    assert!(drawn.text.contains("\\pos(5,6)"), "{}", drawn.text);
}

#[test]
fn a_gradient_by_character_counts_adjacent_blocks_as_one() {
    let gradient = |text: &str| {
        let mut host = TestHost::default();
        set_up(&mut host, &hydra_case(&[text], false));
        host.caret = (3, 3);
        let mut tool = AllTagsTool::new();
        tool.set_toggled(PASTE_GRADIENT_TEXT_INCREASE << 20, None);
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert!(tool.set_value("to0", "8", &mut host, ValueEdit::Commit));
        text_of(host.s.as_ref().unwrap(), host.targets[0])
    };
    let split = gradient("{\\blur2}{\\i1}abc");
    assert!(split.contains("}{\\i1"), "{split}");
    assert_eq!(split.replace("}{", ""), gradient("{\\blur2\\i1}abc"));
}

#[test]
fn an_edit_reaches_the_text_the_mode_shows() {
    let original = "{\\pos(100,100)\\frz10}A";
    let translation = "{\\pos(100,100)\\frz10}B";
    for tl in [false, true] {
        for (family, name) in [("shift", "shiftX"), ("rotate", "frz")] {
            let mut host = TestHost::default();
            let mut case = hydra_case(&[original, original], true);
            case.tl = tl;
            case.translations = vec![translation.to_owned(); 2];
            set_up(&mut host, &case);
            let mut tool: Box<dyn VisualTool> = if family == "shift" {
                let mut shifter = PositionShifterTool::new();
                shifter.set_toggled(shift_kind::POSITION, None);
                Box::new(shifter)
            } else {
                Box::new(RotationZTool::new())
            };
            tool.selected(&mut host);
            tool.reset(&mut host);
            assert!(tool.set_value(name, "30", &mut host, ValueEdit::Commit));
            let edited = if family == "shift" {
                "{\\pos(130,100)\\frz10}"
            } else {
                "{\\pos(100,100)\\frz30}"
            };
            let (text, shown) = if tl {
                (original.to_owned(), format!("{edited}B"))
            } else {
                (format!("{edited}A"), translation.to_owned())
            };
            for &id in &host.targets {
                let line = line_of(host.s.as_ref().unwrap(), id);
                assert_eq!(String::from_utf8_lossy(&line.text), text, "{family}, {tl}");
                assert_eq!(
                    String::from_utf8_lossy(line.translation()),
                    shown,
                    "{family}, {tl}"
                );
            }
        }
    }
}

#[test]
fn a_dragged_drawing_follows_the_pointer_at_any_drawing_scale() {
    let mut host = TestHost::default();
    set_up(
        &mut host,
        &hydra_case(&["{\\an7\\pos(960,540)\\p2}m 0 0 l 200 0 200 200"], false),
    );
    let mut shifter = PositionShifterTool::new();
    shifter.set_toggled(shift_kind::DRAWING, None);
    shifter.selected(&mut host);
    shifter.reset(&mut host);
    for (kind, x, button, left) in [
        (PointerKind::Press, 320, PointerButton::Left, true),
        (PointerKind::Move, 330, PointerButton::None, true),
        (PointerKind::Release, 330, PointerButton::Left, false),
    ] {
        shifter.pointer(&pointer_at(kind, x, 180, button, left), &mut host);
    }
    assert_eq!(
        text_of(host.s.as_ref().unwrap(), host.targets[0]),
        "{\\an7\\pos(960,540)\\p2}m 60 0 l 260 0 260 200"
    );
}

#[test]
fn moving_the_helper_point_leaves_the_lines_alone() {
    let text = "{\\move(300,300,600,600)}x";
    let tools: [Box<dyn VisualTool>; 2] =
        [Box::new(PositionTool::new()), Box::new(MoveTool::new())];
    for mut tool in tools {
        let mut host = TestHost::default();
        set_up(&mut host, &hydra_case(&[text, text], true));
        tool.selected(&mut host);
        tool.reset(&mut host);
        let steps = host.s.as_ref().unwrap().history_size();
        for (kind, x, button, left) in [
            (PointerKind::Press, 300, PointerButton::Middle, false),
            (PointerKind::Release, 300, PointerButton::Middle, false),
            (PointerKind::Press, 300, PointerButton::Left, true),
            (PointerKind::Move, 330, PointerButton::None, true),
            (PointerKind::Release, 330, PointerButton::Left, false),
        ] {
            tool.pointer(&pointer_at(kind, x, 60, button, left), &mut host);
        }
        let session = host.s.as_ref().unwrap();
        assert_eq!(session.history_size(), steps);
        for &id in &host.targets {
            assert_eq!(text_of(session, id), text);
        }
    }
}

#[test]
fn each_move_nudge_adds_one_pixel_to_every_picked_line() {
    let mut host = TestHost::default();
    let text = "{\\move(300,300,600,600)}x";
    set_up(&mut host, &hydra_case(&[text, text], true));
    let mut tool = MoveTool::new();
    tool.selected(&mut host);
    tool.reset(&mut host);
    for (alt, moved) in [
        (false, "{\\move(301,300,600,600,"),
        (false, "{\\move(302,300,600,600,"),
        (true, "{\\move(302,300,601,600,"),
        (true, "{\\move(302,300,602,600,"),
    ] {
        for release in [false, true] {
            let key = Key {
                key: keys::RIGHT,
                release,
                alt,
                ..Key::default()
            };
            assert!(tool.key(&key, &mut host));
        }
        tool.reset(&mut host);
        for &id in &host.targets {
            let now = text_of(host.s.as_ref().unwrap(), id);
            assert!(now.starts_with(moved), "{now}");
        }
    }
}

#[test]
fn a_scaled_vector_clip_turns_about_the_same_origin() {
    let mut text = "{\\clip(2,m 100 100 l 200 100 200 200)}x".to_owned();
    change_clip_rotation_z(
        &mut TagFind::default(),
        &mut text,
        PointF::new(50.1, 50.1),
        0.0,
        -1.0,
    );
    assert!(text.contains("(2,m 101 101 l 1 101 1 1"), "{text}");
}
