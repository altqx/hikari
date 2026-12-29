use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::{
    Gesture, LegacyTimebase, RotationXYTool, RotationZTool, ScaleTool, SourceGeometry, ToolValue,
    ValueEdit, VideoView, VisualHost, VisualTool,
};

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

struct TestHost {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    targets: Vec<LineId>,
    time: i64,
    base: LegacyTimebase,
    fixed_measure: FixedMeasure,
    caret: (usize, usize),
    needs_reset: bool,
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            v: VideoView::default(),
            s: None,
            g: None,
            targets: Vec::new(),
            time: 0,
            base: LegacyTimebase::default(),
            fixed_measure: FixedMeasure,
            caret: (0, 0),
            needs_reset: false,
        }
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
        let session = self.s.as_mut().ok_or(CommandRefusal::Invalid)?;
        let steps = session.history_size();
        let res = g.commit(session);
        if session.history_size() > steps {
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
        Some(&self.fixed_measure)
    }

    fn editor_selection(&self) -> (usize, usize) {
        self.caret
    }

    fn set_editor_selection(&mut self, from: usize, to: usize) {
        self.caret = (from, to);
    }
}

fn set_up(host: &mut TestHost, text: &str) {
    host.v.set_client(640, 400, 40);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 0,
        sar_den: 1,
    });
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Garamond,40,&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,0,2,2,2,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
    );
    let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
    let active = session.document().lines().next().unwrap().id;
    session.set_selection(Selection {
        active: Some(active),
        selected: BTreeSet::from([active]),
        anchor: Some(active),
        extent: None,
    });
    host.s = Some(session);
    host.targets.push(active);
    host.time = 1500;
    host.base = LegacyTimebase::new(Vec::new(), 25.0);
}

fn flush_host_reset(tool: &mut dyn VisualTool, host: &mut TestHost) {
    if host.needs_reset {
        host.needs_reset = false;
        if !tool.keeps_state_after_commit() {
            tool.reset(host);
        }
    }
}

fn text_of(host: &TestHost) -> String {
    String::from_utf8_lossy(&line_of(host.s.as_ref().unwrap(), host.active_line().unwrap()).text)
        .into_owned()
}

fn value_of(tool: &dyn VisualTool, host: &dyn VisualHost, name: &str) -> ToolValue {
    tool.values(host)
        .into_iter()
        .find(|v| v.name == name)
        .unwrap_or_default()
}

#[test]
fn typed_and_scrubbed_values_are_one_step_each() {
    let escape = |host: &mut TestHost, tool: &mut dyn VisualTool| {
        host.cancel_gesture();
        tool.reset(host);
    };
    {
        let mut host = TestHost::default();
        set_up(&mut host, "{\\pos(960,540)}Hello");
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
        set_up(&mut host, "{\\pos(960,540)}Turn");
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
        set_up(&mut host, "{\\pos(960,540)\\frx10}Tilt");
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
