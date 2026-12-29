use std::collections::BTreeSet;

use hikari_document::Selection;
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::gradient::{Mode, Problem};
use hikari_visual_tools::{
    GradientTool, Key, PointF, Pointer, PointerButton, PointerKind, ToolNotice, ValueEdit,
    VisualHost, VisualTool, keys,
};

use crate::visual_text_on_path::Host;

struct Fixture {
    host: Host,
    tool: GradientTool,
}

impl Fixture {
    fn new(texts: &[&str]) -> Self {
        let mut dialogue = String::new();
        for t in texts {
            dialogue.push_str("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,");
            dialogue.push_str(t);
            dialogue.push('\n');
        }
        let mut host = Host::open(&dialogue);
        host.measures = false;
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
    let overlay = f.tool.overlay(&f.host);
    assert_eq!(
        overlay.texts.last().unwrap().text,
        "visual-tools-choose-a-tag-for-the"
    );
    assert_eq!(f.count(), 1);
}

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
