use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::LineId;
use hikari_visual_tools::text_on_path::{Options, Path, glyph_text, place, units};
use hikari_visual_tools::{
    BatchPicker, Family, Gesture, Key, LegacyTimebase, Pointer, PointerButton, PointerKind,
    SourceGeometry, TextOnPathProblem, TextOnPathTool, ToolNotice, ValueEdit, VideoView,
    VisualHost, VisualTool, family_info, family_of_hotkey, keys, make_visual_tool, rail_order,
    text_on_path_problem_text,
};

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

#[derive(Default)]
struct FixedMeasure {
    calls: AtomicUsize,
}

impl FixedMeasure {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }

    fn reset(&self) {
        self.calls.store(0, Ordering::Relaxed);
    }
}

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let fs = style.font_size;
        let utf16_len = text.encode_utf16().count();
        Some(TextExtents {
            width: utf16_len as f64 * fs * 0.5,
            height: fs,
            descent: 0.0,
            ext_lead: 0.0,
        })
    }
}

struct Host {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    picker: BatchPicker,
    measurer: FixedMeasure,
    measures: bool,
    frames: LegacyTimebase,
    bells: i32,
    notices: Vec<ToolNotice>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            v: VideoView::default(),
            s: None,
            g: None,
            picker: BatchPicker::default(),
            measurer: FixedMeasure::default(),
            measures: true,
            frames: LegacyTimebase::default(),
            bells: 0,
            notices: Vec::new(),
        }
    }
}

impl VisualHost for Host {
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
            .map_or_else(Vec::new, |s| self.picker.targets(s))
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
        let gesture = Gesture::begin(session, targets, history)?;
        self.g = Some(gesture);
        Ok(())
    }

    fn gesture(&self) -> Option<&Gesture> {
        self.g.as_ref()
    }

    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.g.as_mut()
    }

    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let gesture = self.g.take().ok_or(CommandRefusal::Invalid)?;
        let session = self.s.as_mut().ok_or(CommandRefusal::Invalid)?;
        gesture.commit(session)
    }

    fn cancel_gesture(&mut self) {
        self.g = None;
    }

    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.chars().count() as i32, 14)
    }

    fn tool_changed(&mut self) {}

    fn timebase(&self) -> LegacyTimebase {
        self.frames.clone()
    }

    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        self.measures
            .then_some(&self.measurer as &dyn TextMeasurePort)
    }

    fn bell(&mut self) {
        self.bells += 1;
    }

    fn notice(&mut self, notice: ToolNotice) {
        self.notices.push(notice);
    }
}

const HEADER: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
MarginV, Encoding\nStyle: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,\
&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n[Events]\nFormat: Layer, \
Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

struct Fixture {
    host: Host,
    tool: TextOnPathTool,
}

impl Fixture {
    fn new(text: &str) -> Self {
        Self::with_end(text, "0:00:01.00")
    }

    fn with_end(text: &str, end: &str) -> Self {
        let ass = format!("{HEADER}Dialogue: 0,0:00:00.00,{end},Default,,0,0,0,,{text}\n");
        let mut host = Host {
            s: Some(DocumentSession::new(load(&ass), false)),
            ..Default::default()
        };
        host.v.set_client(640, 360, 0);
        host.v.set_script(640, 360);
        host.v.open(SourceGeometry {
            width: 640,
            height: 360,
            sar_num: 1,
            sar_den: 1,
        });
        let first = host
            .s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .id;
        let mut selected = BTreeSet::new();
        selected.insert(first);
        host.s.as_mut().unwrap().set_selection(Selection {
            active: Some(first),
            selected,
            anchor: Some(first),
            extent: None,
        });
        let mut f = Self {
            host,
            tool: TextOnPathTool::new(),
        };
        f.tool.selected(&mut f.host);
        f
    }

    fn text(&self, index: usize) -> String {
        let line = self
            .host
            .s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .nth(index)
            .unwrap();
        String::from_utf8(line.text.clone()).unwrap()
    }

    fn count(&self) -> usize {
        self.host.s.as_ref().unwrap().document().lines().count()
    }

    fn enter(&mut self) -> bool {
        let k = Key {
            key: keys::RETURN,
            ..Key::default()
        };
        self.tool.key(&k, &mut self.host)
    }

    fn click(&mut self, x: f64, y: f64) {
        let px = x as i32;
        let py = y as i32;
        self.tool.pointer(
            &Pointer {
                kind: PointerKind::Press,
                x: px,
                y: py,
                button: PointerButton::Left,
                left_down: true,
                ..Pointer::default()
            },
            &mut self.host,
        );
        self.tool.pointer(
            &Pointer {
                kind: PointerKind::Release,
                x: px,
                y: py,
                button: PointerButton::Left,
                ..Pointer::default()
            },
            &mut self.host,
        );
    }

    fn value(&self, name: &str) -> String {
        for v in self.tool.values(&self.host) {
            if v.name == name {
                return v.text;
            }
        }
        "-".to_owned()
    }
}

// parity: VisualTextOnPath.IsTheLastFamilyOnTheRailWithItsOwnCommand
#[test]
fn visual_text_on_path_is_the_last_family_on_the_rail_with_its_own_command() {
    assert_eq!(*rail_order().last().unwrap(), Family::TextOnPath);
    assert_eq!(
        family_of_hotkey("VIDEO_TOOL_TEXT_ON_PATH"),
        Some(Family::TextOnPath)
    );
    assert_eq!(family_info(Family::TextOnPath).history, "Text on path");
    assert_eq!(
        make_visual_tool(Family::TextOnPath).unwrap().family(),
        Family::TextOnPath
    );
}

// parity: VisualTextOnPath.TheClipSeedsAPreviewThatEnterCommitsAsOneStep
#[test]
fn visual_text_on_path_the_clip_seeds_a_preview_that_enter_commits_as_one_step() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)\\c&H0000FF&}Sign");
    let original = f
        .host
        .s
        .as_ref()
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    let preview = f.tool.preview_lines(&f.host);
    assert_eq!(preview.len(), 4);
    assert_eq!(
        String::from_utf8(preview[0].text.clone()).unwrap(),
        "{\\c&H0000FF&\\an2\\pos(110,300)\\frz0}S"
    );
    assert_eq!(f.tool.hidden_lines(&f.host), vec![original]);
    assert_eq!(f.value("lines"), "4");
    let steps = f.host.s.as_ref().unwrap().history_steps().len();

    assert!(f.enter());
    assert_eq!(f.host.s.as_ref().unwrap().history_steps().len(), steps + 1);
    assert_eq!(
        String::from_utf8_lossy(
            &f.host
                .s
                .as_ref()
                .unwrap()
                .history_steps()
                .last()
                .unwrap()
                .name
        ),
        "Text on path"
    );
    assert_eq!(f.count(), 5);
    assert!(
        f.host
            .s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .comment
    );
    assert_eq!(f.text(4), "{\\c&H0000FF&\\an2\\pos(170,300)\\frz0}n");
    assert_eq!(f.host.s.as_ref().unwrap().selection().selected.len(), 4);
    assert!(f.host.s.as_mut().unwrap().undo());
    assert_eq!(f.count(), 1);
}

// parity: VisualTextOnPath.WithoutAPathNothingIsPendingAndApplyRings
#[test]
fn visual_text_on_path_without_a_path_nothing_is_pending_and_apply_rings() {
    let mut f = Fixture::new("Sign");
    assert!(!f.tool.has_pending());
    assert_eq!(f.tool.problem(), Some(TextOnPathProblem::NoPath));
    assert!(!f.tool.apply(&mut f.host));
    assert_eq!(f.host.bells, 1);
    assert_eq!(f.host.notices.len(), 1);
    assert_eq!(
        f.host.notices[0],
        ToolNotice::TextOnPathProblem(TextOnPathProblem::NoPath)
    );
    assert_eq!(
        text_on_path_problem_text(TextOnPathProblem::NoPath),
        "Draw a path, or give the line a vector clip"
    );
}

// parity: VisualTextOnPath.ThePointEditorDrawsThePath
#[test]
fn visual_text_on_path_the_point_editor_draws_the_path() {
    let mut f = Fixture::new("Sign");
    f.click(100.0, 200.0);
    f.click(400.0, 200.0);
    assert!(f.tool.has_pending());
    assert_eq!(f.tool.preview_lines(&f.host).len(), 4);
}

// parity: VisualTextOnPath.LayoutOptionsChangeThePreview
#[test]
fn visual_text_on_path_layout_options_change_the_preview() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)}Sign");
    assert!(f.tool.set_option("align1", 1, &mut f.host));
    let centred = f.tool.preview_lines(&f.host);
    assert_eq!(
        String::from_utf8(centred[0].text.clone()).unwrap(),
        "{\\an2\\pos(270,300)\\frz0}S"
    );
    assert!(
        f.tool
            .set_value("offset", "10", &mut f.host, ValueEdit::Commit)
    );
    let moved = f.tool.preview_lines(&f.host);
    assert_eq!(
        String::from_utf8(moved[0].text.clone()).unwrap(),
        "{\\an2\\pos(280,300)\\frz0}S"
    );
    assert!(f.tool.set_option("rotate", 0, &mut f.host));
    let flat = f.tool.preview_lines(&f.host);
    assert_eq!(
        String::from_utf8(flat[0].text.clone()).unwrap(),
        "{\\an2\\pos(280,300)}S"
    );
}

// parity: VisualTextOnPath.TextLongerThanThePathShowsHowFarItRunsOn
#[test]
fn visual_text_on_path_text_longer_than_the_path_shows_how_far_it_runs_on() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 140 300)}Sign");
    assert!((f.tool.overflow() - 40.0).abs() < 1e-9);
    assert_eq!(f.value("overflow"), "40");
    assert!(f.enter());
    assert_eq!(f.count(), 5);
}

// parity: VisualTextOnPath.SlideMakesALinePerGraphemeForEachStep
#[test]
fn visual_text_on_path_slide_makes_a_line_per_grapheme_for_each_step() {
    let mut f = Fixture::with_end("{\\clip(m 100 300 l 500 300)}Sign", "0:00:01.00");
    let t: Vec<i32> = (0..60).map(|i| i * 40).collect();
    f.host.frames = LegacyTimebase::new(t, 25.0);
    assert!(f.tool.set_option("slide", 1, &mut f.host));
    assert!(
        f.tool
            .set_value("every", "5", &mut f.host, ValueEdit::Commit)
    );
    assert_eq!(f.value("lines"), "20");
    let preview = f.tool.preview_lines(&f.host);
    assert_eq!(preview.len(), 20);
    assert_eq!(preview[0].start.value.microseconds(), 0);
    assert_eq!(
        preview[4].start.value.microseconds(),
        preview[0].end.value.microseconds()
    );
    assert_eq!(preview[19].end.value.microseconds(), 1_000_000);
    assert!(f.enter());
    assert_eq!(f.count(), 21);
    assert_eq!(
        f.host
            .s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .nth(20)
            .unwrap()
            .end
            .value
            .microseconds(),
        1_000_000
    );
}

// parity: VisualTextOnPath.SlideWithoutVideoFramesSaysSo
#[test]
fn visual_text_on_path_slide_without_video_frames_says_so() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)}Sign");
    assert!(f.tool.set_option("slide", 1, &mut f.host));
    assert_eq!(f.tool.problem(), Some(TextOnPathProblem::NoFrames));
    assert!(!f.tool.has_pending());
}

// parity: VisualTextOnPath.EscDropsThePreview
#[test]
fn visual_text_on_path_esc_drops_the_preview() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)}Sign");
    assert!(f.tool.has_pending());
    assert!(f.tool.cancel_pending(&mut f.host));
    assert!(!f.tool.has_pending());
    assert!(f.tool.preview_lines(&f.host).is_empty());
    assert_eq!(f.count(), 1);
}

// parity: VisualTextOnPath.HoverDoesNotRemeasureOrRebuild
#[test]
fn visual_text_on_path_hover_does_not_remeasure_or_rebuild() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)}Sign text on a path");
    assert!(f.tool.has_pending());
    f.host.measurer.reset();
    for i in 0..20 {
        f.tool.pointer(
            &Pointer {
                kind: PointerKind::Move,
                x: 150 + i * 5,
                y: 100,
                ..Pointer::default()
            },
            &mut f.host,
        );
    }
    assert_eq!(f.host.measurer.calls(), 0);
}

// parity: VisualTextOnPath.HandleDragReusesMeasuredUnits
#[test]
fn visual_text_on_path_handle_drag_reuses_measured_units() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)}Sign text on a path");
    assert!(f.tool.has_pending());
    assert!(f.tool.set_option("mode0", 1, &mut f.host));
    let before = f.tool.preview_lines(&f.host);
    assert!(!before.is_empty());
    f.host.measurer.reset();

    f.tool.pointer(
        &Pointer {
            kind: PointerKind::Press,
            x: 100,
            y: 300,
            button: PointerButton::Left,
            left_down: true,
            ..Pointer::default()
        },
        &mut f.host,
    );
    for i in 1..=10 {
        f.tool.pointer(
            &Pointer {
                kind: PointerKind::Move,
                x: 100 + i * 4,
                y: 300 - i * 2,
                button: PointerButton::None,
                left_down: true,
                ..Pointer::default()
            },
            &mut f.host,
        );
    }
    f.tool.pointer(
        &Pointer {
            kind: PointerKind::Release,
            x: 140,
            y: 280,
            button: PointerButton::Left,
            left_down: false,
            ..Pointer::default()
        },
        &mut f.host,
    );

    assert_eq!(f.host.measurer.calls(), 0);
    let after = f.tool.preview_lines(&f.host);
    assert_eq!(after.len(), before.len());
    assert_ne!(after[0].text, before[0].text);
}

// parity: VisualTextOnPath.SplineAndCubicPathsPlaceIdentically
#[test]
fn visual_text_on_path_spline_and_cubic_paths_place_identically() {
    let cubic = Fixture::new("{\\clip(m 60 300 b 160 120 340 120 460 300)}Sign");
    let cubic_preview = cubic.tool.preview_lines(&cubic.host);
    assert_eq!(cubic_preview.len(), 4);

    let path_cubic = Path::from_drawing("m 60 300 b 160 120 340 120 460 300", 1.0);
    let units_cubic = units(
        "{\\clip(m 60 300 b 160 120 340 120 460 300)}Sign",
        |raw| raw.encode_utf16().count() as f64 * 20.0,
        true,
    );
    let placed_cubic = place(&path_cubic, &units_cubic, &Options::default(), None);
    assert_eq!(placed_cubic.glyphs.len(), 4);
    for i in 0..4 {
        assert_eq!(
            String::from_utf8(cubic_preview[i].text.clone()).unwrap(),
            glyph_text(
                &units_cubic[placed_cubic.glyphs[i].unit],
                &placed_cubic.glyphs[i],
                true
            )
        );
    }

    let spline = Fixture::new("{\\clip(m 60 300 s 160 120 340 120 460 300 c)}Sign");
    let spline_preview = spline.tool.preview_lines(&spline.host);
    assert_eq!(spline_preview.len(), 4);
    let path_spline = Path::from_drawing("m 60 300 s 160 120 340 120 460 300 c", 1.0);
    let placed_spline = place(&path_spline, &units_cubic, &Options::default(), None);
    assert_eq!(placed_spline.glyphs.len(), 4);
    for i in 0..4 {
        assert_eq!(
            String::from_utf8(spline_preview[i].text.clone()).unwrap(),
            glyph_text(
                &units_cubic[placed_spline.glyphs[i].unit],
                &placed_spline.glyphs[i],
                true
            )
        );
    }
}

// parity: VisualTextOnPath.RotateAndTextChangeInvalidateCachedUnits
#[test]
fn visual_text_on_path_rotate_and_text_change_invalidate_cached_units() {
    let mut f = Fixture::new("{\\clip(m 100 300 l 500 300)\\frz30}Sign");
    f.host.measurer.reset();
    assert!(f.tool.set_option("align1", 1, &mut f.host));
    assert_eq!(f.host.measurer.calls(), 0);

    assert!(f.tool.set_option("rotate", 0, &mut f.host));
    assert!(f.host.measurer.calls() > 0);

    f.host.measurer.reset();
    let id = f
        .host
        .s
        .as_ref()
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        f.host
            .s
            .as_mut()
            .unwrap()
            .edit_draft_text(id, b"{\\clip(m 100 300 l 500 300)}Changed".to_vec())
    );
    assert!(
        f.tool
            .set_value("offset", "5", &mut f.host, ValueEdit::Commit)
    );
    assert!(f.host.measurer.calls() > 0);
    assert_eq!(f.tool.preview_lines(&f.host).len(), 7);
}
