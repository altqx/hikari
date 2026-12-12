use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::gradient::{Mode, Problem};
use hikari_visual_tools::gradient_geometry::Point;
use hikari_visual_tools::{
    BatchPicker, FAMILY_COUNT, Family, Gesture, GradientTool, Key, PointF, Pointer, PointerButton,
    PointerKind, SourceGeometry, ToolNotice, ValueEdit, VideoView, VisualHost, VisualTool,
    family_of_hotkey, gradient_problem_text, keys, make_visual_tool, rail_order,
};

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

#[derive(Default)]
struct Host {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    picker: BatchPicker,
    bells: i32,
    notices: Vec<ToolNotice>,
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
    tool: GradientTool,
}

impl Fixture {
    fn new(texts: &[&str]) -> Self {
        let mut ass = HEADER.to_owned();
        for t in texts {
            ass.push_str("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,");
            ass.push_str(t);
            ass.push('\n');
        }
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
        let mut f = Self {
            host,
            tool: GradientTool::new(),
        };
        f.select(0);
        f.tool.selected(&mut f.host);
        f
    }

    fn ids(&self) -> Vec<LineId> {
        self.host
            .s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .map(|l| l.id)
            .collect()
    }

    fn select(&mut self, index: usize) {
        let id = self.ids()[index];
        let mut selected = BTreeSet::new();
        selected.insert(id);
        self.host.s.as_mut().unwrap().set_selection(Selection {
            active: Some(id),
            selected,
            anchor: Some(id),
            extent: None,
        });
    }

    fn line(&self, index: usize) -> Line {
        (**self
            .host
            .s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .nth(index)
            .unwrap())
        .clone()
    }

    fn text(&self, index: usize) -> String {
        String::from_utf8(self.line(index).text).unwrap()
    }

    fn count(&self) -> usize {
        self.host.s.as_ref().unwrap().document().lines().count()
    }

    fn view(&self, x: f64, y: f64) -> PointF {
        let v = &self.host.v;
        PointF::new(
            ((x / f64::from(v.coeff_w())) - f64::from(v.zoom_move().x)) as f32 * v.zoom_scale().x,
            ((y / f64::from(v.coeff_h())) - f64::from(v.zoom_move().y)) as f32 * v.zoom_scale().y,
        )
    }

    fn press(&mut self, x: f64, y: f64) {
        let p = self.view(x, y);
        self.tool.pointer(
            &Pointer {
                kind: PointerKind::Press,
                x: p.x as i32,
                y: p.y as i32,
                button: PointerButton::Left,
                left_down: true,
                ..Pointer::default()
            },
            &mut self.host,
        );
    }

    fn move_to(&mut self, x: f64, y: f64) {
        let p = self.view(x, y);
        self.tool.pointer(
            &Pointer {
                kind: PointerKind::Move,
                x: p.x as i32,
                y: p.y as i32,
                button: PointerButton::None,
                left_down: true,
                ..Pointer::default()
            },
            &mut self.host,
        );
    }

    fn release(&mut self, x: f64, y: f64) {
        let p = self.view(x, y);
        self.tool.pointer(
            &Pointer {
                kind: PointerKind::Release,
                x: p.x as i32,
                y: p.y as i32,
                button: PointerButton::Left,
                ..Pointer::default()
            },
            &mut self.host,
        );
    }

    fn drag(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) {
        self.press(x1, y1);
        self.move_to((x1 + x2) / 2.0, (y1 + y2) / 2.0);
        self.move_to(x2, y2);
        self.release(x2, y2);
    }

    fn enter(&mut self) -> bool {
        let k = Key {
            key: keys::RETURN,
            ..Key::default()
        };
        self.tool.key(&k, &mut self.host)
    }

    fn mode(&mut self, m: Mode) {
        assert!(
            self.tool
                .set_option(&format!("mode{}", m as usize), 1, &mut self.host)
        );
    }
}

const SIGN: &str = "{\\pos(320,180)\\clip(100,100,300,200)}Sign";

// parity: VisualGradient.ComesBeforeTextOnPathOnTheRailAndIsChosenByItsCommand
#[test]
fn visual_gradient_comes_before_text_on_path_on_the_rail_and_is_chosen_by_its_command() {
    assert_eq!(rail_order()[FAMILY_COUNT - 2], Family::Gradient);
    assert_eq!(
        family_of_hotkey("VIDEO_TOOL_GRADIENT"),
        Some(Family::Gradient)
    );
    assert_eq!(
        make_visual_tool(Family::Gradient).unwrap().family(),
        Family::Gradient
    );
}

// parity: VisualGradient.ADragPreviewsStripsThatEnterCommitsAsOneStep
#[test]
fn visual_gradient_a_drag_previews_strips_that_enter_commits_as_one_step() {
    let mut f = Fixture::new(&[SIGN]);
    let original = f.ids()[0];
    assert!(!f.tool.has_pending());
    f.drag(100.0, 150.0, 300.0, 150.0);
    assert!(f.tool.has_pending());
    assert!(f.tool.problem().is_none());
    let preview = f.tool.preview_lines(&f.host);
    assert!(preview.len() > 1);
    assert_eq!(f.tool.hidden_lines(&f.host), vec![original]);
    for l in &preview {
        assert!(String::from_utf8_lossy(&l.text).contains("\\clip("));
    }
    assert_eq!(f.count(), 1);

    assert!(f.enter());
    assert!(!f.tool.has_pending());
    assert_eq!(f.count(), 1 + preview.len());
    assert!(f.line(0).comment);
    assert_eq!(f.text(0), SIGN);
    for (i, p) in preview.iter().enumerate() {
        assert!(!f.line(i + 1).comment);
        assert_eq!(f.line(i + 1).text, p.text);
        assert!(
            f.host
                .s
                .as_ref()
                .unwrap()
                .selection()
                .selected
                .contains(&f.line(i + 1).id)
        );
    }
    assert_eq!(
        f.host.s.as_ref().unwrap().selection().active,
        Some(f.line(1).id)
    );
    assert!(f.host.s.as_ref().unwrap().can_undo());
    assert!(f.host.s.as_mut().unwrap().undo());
    assert_eq!(f.count(), 1);
    assert!(!f.line(0).comment);
}

// parity: VisualGradient.EscDropsThePreviewWithoutTouchingTheFile
#[test]
fn visual_gradient_esc_drops_the_preview_without_touching_the_file() {
    let mut f = Fixture::new(&[SIGN]);
    f.drag(100.0, 150.0, 300.0, 150.0);
    assert!(f.tool.has_pending());
    assert!(f.tool.cancel_pending(&mut f.host));
    assert!(!f.tool.has_pending());
    assert!(f.tool.preview_lines(&f.host).is_empty());
    assert!(f.tool.hidden_lines(&f.host).is_empty());
    assert!(!f.enter());
    assert_eq!(f.count(), 1);
    assert!(!f.host.s.as_ref().unwrap().can_undo());
}

// parity: VisualGradient.ValuesAndOptionsChangeThePreviewLive
#[test]
fn visual_gradient_values_and_options_change_the_preview_live() {
    let mut f = Fixture::new(&[SIGN]);
    f.drag(100.0, 150.0, 300.0, 150.0);
    let before = f.tool.preview_lines(&f.host).len();
    assert!(
        f.tool
            .set_value("strip", "50", &mut f.host, ValueEdit::Sample)
    );
    assert_eq!(f.tool.preview_lines(&f.host).len(), 4);
    assert!(f.tool.preview_lines(&f.host).len() < before);
    assert!(f.tool.set_value("to0", "0", &mut f.host, ValueEdit::Commit));
    assert!(f.tool.set_value("to1", "0", &mut f.host, ValueEdit::Commit));
    assert!(
        f.tool
            .set_value("to2", "255", &mut f.host, ValueEdit::Commit)
    );
    let last_text =
        String::from_utf8_lossy(&f.tool.preview_lines(&f.host).last().unwrap().text).into_owned();
    assert!(last_text.contains("\\1c&HFF0000&"));
    assert!(
        !f.tool
            .set_value("strip", "wide", &mut f.host, ValueEdit::Commit)
    );
    assert_eq!(f.count(), 1);
    assert!(!f.host.s.as_ref().unwrap().can_undo());
}

// parity: VisualGradient.WithoutATagThePreviewExplainsAndApplyRefuses
#[test]
fn visual_gradient_without_a_tag_the_preview_explains_and_apply_refuses() {
    let mut f = Fixture::new(&[SIGN]);
    assert_eq!(f.tool.current_tag(), "1c");
    assert!(f.tool.set_option("removeTag", 1, &mut f.host));
    assert!(f.tool.spec().tags.is_empty());
    f.drag(100.0, 150.0, 300.0, 150.0);
    assert_eq!(f.tool.problem(), Some(Problem::NoTags));
    assert!(!f.tool.apply(&mut f.host));
    assert_eq!(f.host.bells, 1);
    assert_eq!(f.host.notices.len(), 1);
    assert_eq!(
        f.host.notices[0],
        ToolNotice::GradientProblem(Problem::NoTags)
    );
    assert_eq!(
        gradient_problem_text(Problem::NoTags),
        "Choose a tag for the gradient"
    );
    assert!(!f.tool.overlay(&f.host).texts.is_empty());
    assert_eq!(f.count(), 1);
}

// parity: VisualGradient.PickedLinesCommentEveryStopAndFollowTheLast
#[test]
fn visual_gradient_picked_lines_comment_every_stop_and_follow_the_last() {
    let mut f = Fixture::new(&[
        "{\\clip(100,100,300,200)\\1c&H0000FF&}Sign",
        "{\\clip(100,100,300,200)\\1c&HFF0000&}Sign",
    ]);
    let ids = f.ids();
    f.host.picker.pick(ids);
    f.tool.targets_changed(&mut f.host);
    assert!(f.tool.set_option("stops", 1, &mut f.host));
    f.drag(100.0, 150.0, 300.0, 150.0);
    assert!(f.tool.problem().is_none());
    let strips = f.tool.preview_lines(&f.host).len();
    assert!(strips > 1);
    assert_eq!(f.tool.hidden_lines(&f.host).len(), 2);
    assert!(f.tool.apply(&mut f.host));
    assert_eq!(f.count(), 2 + strips);
    assert!(f.line(0).comment);
    assert!(f.line(1).comment);
    assert!(f.text(2).contains("\\1c&H0000FF&"));
    assert!(f.text(f.count() - 1).contains("\\1c&HFF0000&"));
}

// parity: VisualGradient.ByCharacterPreviewsAsSoonAsItIsChosen
#[test]
fn visual_gradient_by_character_previews_as_soon_as_it_is_chosen() {
    let mut f = Fixture::new(&["{\\1c&H0000FF&}abcd"]);
    assert!(f.tool.set_option("steps", 1, &mut f.host));
    f.mode(Mode::ByChar);
    assert!(f.tool.has_pending());
    let preview = f.tool.preview_lines(&f.host);
    assert_eq!(preview.len(), 1);
    let text = String::from_utf8_lossy(&preview[0].text);
    assert!(text.contains("}a{"));
    assert!(text.contains("}d"));
    assert!(f.enter());
    assert_eq!(f.count(), 1);
    assert_eq!(f.line(0).text, preview[0].text);
    assert!(!f.tool.has_pending());
}

// parity: VisualGradient.WedgeTurnsTheLineIntoAMaskFromItsThreePointClip
#[test]
fn visual_gradient_wedge_turns_the_line_into_a_mask_from_its_three_point_clip() {
    let mut f = Fixture::new(&["{\\clip(m 100 100 l 300 100 300 160)\\1c&H0000FF&}Sign"]);
    f.mode(Mode::Wedge);
    assert!(f.tool.has_pending());
    assert_eq!(f.tool.spec().mask.p1, Point { x: 100.0, y: 100.0 });
    assert_eq!(f.tool.spec().mask.p3, Point { x: 300.0, y: 160.0 });
    let preview = f.tool.preview_lines(&f.host);
    assert_eq!(preview.len(), 1);
    let text = String::from_utf8_lossy(&preview[0].text);
    assert!(text.contains("\\p1}m "));
    assert!(!text.contains("\\clip"));
}

// parity: VisualGradient.RefusesWhileTheLineIsEditedElsewhere
#[test]
fn visual_gradient_refuses_while_the_line_is_edited_elsewhere() {
    let mut f = Fixture::new(&[SIGN]);
    f.drag(100.0, 150.0, 300.0, 150.0);
    let ids = f.ids();
    assert!(f.host.begin_gesture(ids, "Other".to_owned()).is_ok());
    assert!(!f.tool.apply(&mut f.host));
    f.host.cancel_gesture();
    assert_eq!(f.count(), 1);
}
