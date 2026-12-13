#![cfg(feature = "vcpkg")]

use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_libass::renderer::LibassRenderer;
use hikari_subtitle::{Line, LineId};
use hikari_video::overlay::{FontLease, OverlayFrame, RenderSnapshot};
use hikari_visual_tools::clip::{RectangleClipTool, VectorClipTool, put_rectangle};
use hikari_visual_tools::drawing::DrawingTool;
use hikari_visual_tools::perspective::{
    BoxRect, OrgMode, Quad, Transform, quad_to_transform, screen_z, text_to_quad, write_transform,
};
use hikari_visual_tools::position_commands::{Geometry, Size, change_alignment_text};
use hikari_visual_tools::rotation::{RotationXYTool, RotationZTool, XYProjection, project_xy};
use hikari_visual_tools::scale::ScaleTool;
use hikari_visual_tools::shape_presets::{ShapePreset, ShapesEdition, default_shape_presets};
use hikari_visual_tools::style::StyleValues;
use hikari_visual_tools::tiers::Tier;
use hikari_visual_tools::vector::{VectorFrame, VectorPoint, flatten_curve};
use hikari_visual_tools::{
    Gesture, LegacyTimebase, MoveTool, Overlay, PointF, Pointer, PointerButton, PointerKind,
    SourceGeometry, VideoView, VisualHost, VisualTool,
};

const TEST_FONT_FAMILY: &str = "ForkTest Sym0020";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn test_font() -> Arc<Vec<u8>> {
    let path = repo_root().join("tests/fixtures/libass-fork/forktest-sym0020.ttf");
    Arc::new(fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display())))
}

fn ass_script(
    script_w: i32,
    script_h: i32,
    font_size: i32,
    alignment: i32,
    start: &str,
    end: &str,
    text: &str,
) -> Vec<u8> {
    format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {script_w}\nPlayResY: {script_h}\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
         MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{TEST_FONT_FAMILY},{font_size},&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,\
         100,100,0,0,1,0,0,{alignment},0,0,0,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,{start},{end},Default,,0,0,0,,{text}\n"
    )
    .into_bytes()
}

fn render_script(script: Vec<u8>, time_ms: i64, width: i32, height: i32) -> OverlayFrame {
    let renderer = LibassRenderer::new();
    renderer
        .prepare_shared(RenderSnapshot {
            script,
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: test_font(),
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("libass prepare");
    renderer
        .render_shared(time_ms * 1000, width, height)
        .expect("libass render")
}

fn ink_centre(frame: &OverlayFrame) -> Option<(f64, f64)> {
    if frame.empty || frame.pixels.is_empty() {
        return None;
    }
    let px = frame.pixels.as_slice();
    let mut cx = 0.0;
    let mut cy = 0.0;
    let mut weight = 0.0;
    for y in 0..frame.height as usize {
        for x in 0..frame.width as usize {
            let a = f64::from(px[y * frame.stride + x * 4 + 3]) / 255.0;
            cx += (x as f64 + 0.5) * a;
            cy += (y as f64 + 0.5) * a;
            weight += a;
        }
    }
    if weight == 0.0 {
        None
    } else {
        Some((cx / weight, cy / weight))
    }
}

struct RenderHost {
    view: VideoView,
    session: DocumentSession,
    gesture: Option<Gesture>,
    time_ms: i64,
    presets: Vec<ShapePreset>,
}

#[derive(Clone, Copy)]
struct Ratio {
    name: &'static str,
    frame_w: i32,
    frame_h: i32,
    script_w: i32,
    script_h: i32,
    client_w: i32,
    client_h: i32,
}

impl RenderHost {
    fn new(r: Ratio, script: &[u8], time_ms: i64) -> Self {
        let mut view = VideoView::default();
        view.set_client(r.client_w, r.client_h + 40, 40);
        view.set_script(r.script_w, r.script_h);
        view.open(SourceGeometry {
            width: r.frame_w,
            height: r.frame_h,
            sar_num: 0,
            sar_den: 1,
        });
        let doc = SubtitleDocument::new(load_ass(script).document);
        let first = doc.lines().next().expect("dialogue line").id;
        let mut session = DocumentSession::new(doc, false);
        session.set_selection(Selection {
            active: Some(first),
            selected: BTreeSet::from([first]),
            anchor: Some(first),
            extent: None,
        });
        Self {
            view,
            session,
            gesture: None,
            time_ms,
            presets: default_shape_presets(),
        }
    }

    fn text(&self) -> String {
        let line = self
            .session
            .document()
            .lines()
            .next()
            .expect("dialogue line");
        String::from_utf8_lossy(&line.text).into_owned()
    }

    fn to_frame(&self, p: PointF) -> (f64, f64) {
        let rect = self.view.video_rect();
        (
            f64::from(p.x - rect.left as f32) * f64::from(self.view.frame_width())
                / f64::from(rect.width()),
            f64::from(p.y - rect.top as f32) * f64::from(self.view.frame_height())
                / f64::from(rect.height()),
        )
    }
}

impl VisualHost for RenderHost {
    fn view(&self) -> &VideoView {
        &self.view
    }
    fn session(&self) -> Option<&DocumentSession> {
        Some(&self.session)
    }
    fn active_line(&self) -> Option<LineId> {
        self.session.selection().active
    }
    fn batch_targets(&self) -> Vec<LineId> {
        vec![self.session.selection().active.expect("active line")]
    }
    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        let g = Gesture::begin(&self.session, targets, history)?;
        self.gesture = Some(g);
        Ok(())
    }
    fn gesture(&self) -> Option<&Gesture> {
        self.gesture.as_ref()
    }
    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.gesture.as_mut()
    }
    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let g = self.gesture.take().ok_or(CommandRefusal::Invalid)?;
        g.commit(&mut self.session)
    }
    fn cancel_gesture(&mut self) {
        self.gesture = None;
    }
    fn measure_label(&self, _text: &str) -> (i32, i32) {
        (0, 0)
    }
    fn tool_changed(&mut self) {}
    fn video_time_ms(&self) -> i64 {
        self.time_ms
    }
    fn timebase(&self) -> LegacyTimebase {
        LegacyTimebase::new(Vec::new(), 25.0)
    }
    fn shape_presets(&self) -> Option<&[ShapePreset]> {
        Some(&self.presets)
    }
}

// parity: PositionCommandsRender.ChangeAlignmentKeepsTheRenderInPlace
#[test]
fn position_commands_change_alignment_keeps_the_render_in_place() {
    const W: i32 = 640;
    const H: i32 = 360;
    const SIDE: i32 = 40;
    const TOL: f64 = 0.25;

    let square =
        |tags: &str| format!("{{\\bord0\\shad0{tags}\\p1}}m 0 0 l {SIDE} 0 {SIDE} {SIDE} 0 {SIDE}");
    let cases = [
        square("\\an7\\pos(200,120)"),
        square("\\an5\\pos(321.5,180.25)"),
        square("\\an3\\move(100,100,400,300,0,2000)"),
        square("\\an1\\pos(300,200)\\frz30"),
        square("\\an9\\pos(300,200)\\frx20\\fry-15\\org(250,150)"),
        square("\\an2\\pos(300,200)\\clip(290,150,330,190)"),
        square("\\an8\\pos(300,100)\\frz-40\\iclip(m 300 110 l 330 110 330 130 300 130)"),
    ];

    let style_fn = |_: &Line| StyleValues {
        alignment: b"2".to_vec(),
        angle: b"0".to_vec(),
        margin_left: b"0".to_vec(),
        margin_right: b"0".to_vec(),
        margin_vertical: b"0".to_vec(),
        ..StyleValues::default()
    };
    let size_fn = |_: &Line| {
        Some(Size {
            width: f64::from(SIDE),
            height: f64::from(SIDE),
        })
    };
    let g = Geometry {
        width: W,
        height: H,
        style: &style_fn,
        size: &size_fn,
    };

    let render_case = |text: &str| {
        let frame = render_script(
            ass_script(W, H, 40, 2, "0:00:01.00", "0:00:03.00", text),
            1500,
            W,
            H,
        );
        ink_centre(&frame)
    };

    let top_left = render_case(&cases[0]).expect("top-left ink");
    assert!((top_left.0 - (200.0 + f64::from(SIDE) / 2.0)).abs() <= TOL);
    assert!((top_left.1 - (120.0 + f64::from(SIDE) / 2.0)).abs() <= TOL);

    for text in &cases {
        let before = render_case(text).expect("before ink");
        let doc = SubtitleDocument::new(
            load_ass(&ass_script(W, H, 40, 2, "0:00:01.00", "0:00:03.00", text)).document,
        );
        let line = doc.lines().next().expect("line");
        for an in 1..=9 {
            let changed_bytes = change_alignment_text(line, an, &g);
            let changed = String::from_utf8_lossy(&changed_bytes);
            let after = render_case(&changed)
                .unwrap_or_else(|| panic!("empty render for an={an}: {changed}"));
            assert!(
                (after.0 - before.0).abs() <= TOL,
                "an={an} x drift: {} vs {} ({changed})",
                after.0,
                before.0
            );
            assert!(
                (after.1 - before.1).abs() <= TOL,
                "an={an} y drift: {} vs {} ({changed})",
                after.1,
                before.1
            );
        }
    }
}

struct Ink {
    width: usize,
    height: usize,
    alpha: Vec<u8>,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    cx: f64,
    cy: f64,
    weight: f64,
}

fn render_geometry_ink(text: &str) -> Ink {
    const W: i32 = 640;
    const H: i32 = 360;
    let frame = render_script(
        ass_script(W, H, 36, 7, "0:00:01.00", "0:00:02.00", text),
        1500,
        W,
        H,
    );
    let mut ink = Ink {
        width: W as usize,
        height: H as usize,
        alpha: vec![0; (W * H) as usize],
        min_x: 1e9,
        min_y: 1e9,
        max_x: -1.0,
        max_y: -1.0,
        cx: 0.0,
        cy: 0.0,
        weight: 0.0,
    };
    if frame.empty || frame.pixels.is_empty() {
        return ink;
    }
    let px = frame.pixels.as_slice();
    for y in 0..frame.height as usize {
        for x in 0..frame.width as usize {
            let a_u8 = px[y * frame.stride + x * 4 + 3];
            ink.alpha[y * ink.width + x] = a_u8;
            let a = f64::from(a_u8) / 255.0;
            if a <= 0.0 {
                continue;
            }
            ink.min_x = ink.min_x.min(x as f64);
            ink.min_y = ink.min_y.min(y as f64);
            ink.max_x = ink.max_x.max(x as f64);
            ink.max_y = ink.max_y.max(y as f64);
            ink.cx += (x as f64 + 0.5) * a;
            ink.cy += (y as f64 + 0.5) * a;
            ink.weight += a;
        }
    }
    if ink.weight > 0.0 {
        ink.cx /= ink.weight;
        ink.cy /= ink.weight;
    }
    ink
}

#[derive(Clone, Copy, PartialEq)]
struct Affine2 {
    m11: f64,
    m12: f64,
    m21: f64,
    m22: f64,
    dx: f64,
    dy: f64,
}

impl Affine2 {
    fn about_rotate(px: f64, py: f64, deg: f64) -> Self {
        let r = deg * PI / 180.0;
        let c = r.cos();
        let s = r.sin();
        Self {
            m11: c,
            m12: -s,
            m21: s,
            m22: c,
            dx: px - c * px + s * py,
            dy: py - s * px - c * py,
        }
    }

    fn about_scale(px: f64, py: f64, sx: f64, sy: f64) -> Self {
        Self {
            m11: sx,
            m12: 0.0,
            m21: 0.0,
            m22: sy,
            dx: px * (1.0 - sx),
            dy: py * (1.0 - sy),
        }
    }

    fn inverse(self) -> Option<Self> {
        let det = self.m11 * self.m22 - self.m12 * self.m21;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let m11 = self.m22 * inv;
        let m12 = -self.m12 * inv;
        let m21 = -self.m21 * inv;
        let m22 = self.m11 * inv;
        Some(Self {
            m11,
            m12,
            m21,
            m22,
            dx: -(m11 * self.dx + m12 * self.dy),
            dy: -(m21 * self.dx + m22 * self.dy),
        })
    }

    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.m11 * x + self.m12 * y + self.dx,
            self.m21 * x + self.m22 * y + self.dy,
        )
    }
}

fn sample_alpha(ink: &Ink, x: f64, y: f64) -> f64 {
    let sx = x - 0.5;
    let sy = y - 0.5;
    let x0 = sx.floor() as isize;
    let y0 = sy.floor() as isize;
    let fx = sx - x0 as f64;
    let fy = sy - y0 as f64;
    let at = |ix: isize, iy: isize| -> f64 {
        if ix < 0 || iy < 0 || ix >= ink.width as isize || iy >= ink.height as isize {
            0.0
        } else {
            f64::from(ink.alpha[iy as usize * ink.width + ix as usize])
        }
    };
    let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
    let bot = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
    top * (1.0 - fy) + bot * fy
}

fn overlap(before: &Ink, t: Affine2, after: &Ink) -> f64 {
    let inv = t.inverse().expect("invertible affine");
    let mut both = 0u32;
    let mut either = 0u32;
    for y in 0..after.height {
        for x in 0..after.width {
            let (sx, sy) = inv.apply(x as f64 + 0.5, y as f64 + 0.5);
            let a = sample_alpha(before, sx, sy) >= 128.0;
            let b = after.alpha[y * after.width + x] >= 128;
            if a && b {
                both += 1;
            }
            if a || b {
                either += 1;
            }
        }
    }
    if either == 0 {
        0.0
    } else {
        f64::from(both) / f64::from(either)
    }
}

fn expect_mapped_about(
    before: &Ink,
    after: &Ink,
    pivot: PointF,
    about: impl Fn(f64, f64) -> Affine2,
    least: f64,
) {
    let t = about(f64::from(pivot.x), f64::from(pivot.y));
    let at = overlap(before, t, after);
    assert!(
        at >= least,
        "overlap {at} < {least} about ({}, {})",
        pivot.x,
        pivot.y
    );
    for (dx, dy) in [(4.0, 0.0), (-4.0, 0.0), (0.0, 4.0), (0.0, -4.0)] {
        let moved = about(f64::from(pivot.x) + dx, f64::from(pivot.y) + dy);
        if moved == t {
            continue;
        }
        let m = overlap(before, moved, after);
        assert!(
            m < at,
            "overlap {m} not < {at} for pivot moved by ({dx}, {dy})"
        );
    }
}

fn drag(
    tool: &mut dyn VisualTool,
    host: &mut RenderHost,
    button: PointerButton,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
) {
    let mut p = Pointer {
        kind: PointerKind::Press,
        x: x0,
        y: y0,
        button,
        left_down: button == PointerButton::Left,
        right_down: button == PointerButton::Right,
        middle_down: button == PointerButton::Middle,
        ..Pointer::default()
    };
    tool.pointer(&p, host);
    p.kind = PointerKind::Move;
    p.button = PointerButton::None;
    p.x = (x0 + x1) / 2;
    p.y = (y0 + y1) / 2;
    tool.pointer(&p, host);
    p.x = x1;
    p.y = y1;
    tool.pointer(&p, host);
    let r = Pointer {
        kind: PointerKind::Release,
        x: x1,
        y: y1,
        button,
        ..Pointer::default()
    };
    tool.pointer(&r, host);
    tool.reset(host);
}

fn cross_of(o: &Overlay) -> PointF {
    for h in &o.lines {
        if h.from.y == h.to.y && h.to.x - h.from.x == 20.0 {
            for v in &o.lines {
                if v.from.x == v.to.x
                    && v.to.y - v.from.y == 20.0
                    && v.from.x == h.from.x + 10.0
                    && v.from.y == h.from.y - 10.0
                {
                    return PointF::new(v.from.x, h.from.y);
                }
            }
        }
    }
    panic!("the overlay draws no cross");
}

fn arrows_start_of(o: &Overlay) -> PointF {
    assert!(o.lines.len() >= 3);
    let n = o.lines.len();
    let start = o.lines[n - 1].from;
    assert_eq!(o.lines[n - 2].from, start);
    assert_eq!(o.lines[n - 3].from, start);
    start
}

fn without_tag(text: &str, tag: &str) -> String {
    let Some(at) = text.find(tag) else {
        return text.to_owned();
    };
    let bytes = text.as_bytes();
    let mut end = at + 1;
    while end < bytes.len() && bytes[end] != b'\\' && bytes[end] != b'}' {
        end += 1;
    }
    let mut out = String::with_capacity(text.len() - (end - at));
    out.push_str(&text[..at]);
    out.push_str(&text[end..]);
    out
}

fn geometry_host(text: &str) -> RenderHost {
    let script = ass_script(640, 360, 40, 7, "0:00:01.00", "0:00:02.00", text);
    RenderHost::new(
        Ratio {
            name: "geometry",
            frame_w: 1280,
            frame_h: 720,
            script_w: 640,
            script_h: 360,
            client_w: 640,
            client_h: 360,
        },
        &script,
        1500,
    )
}

// parity: VisualGeometry.RotationZTurnsTheInkAboutTheToolsOrigin
#[test]
fn visual_geometry_rotation_z_turns_the_ink_about_the_tools_origin() {
    let mut host = geometry_host("{\\an5\\pos(320,180)}Turning text");
    let mut tool = RotationZTool::new();
    tool.reset(&mut host);
    assert_eq!(tool.org(), PointF::new(320.0, 180.0));
    drag(
        &mut tool,
        &mut host,
        PointerButton::Left,
        320,
        180,
        400,
        220,
    );
    assert_eq!(
        host.text(),
        "{\\org(400,220)\\an5\\pos(320,180)}Turning text"
    );
    assert_eq!(tool.org(), PointF::new(400.0, 220.0));
    drag(
        &mut tool,
        &mut host,
        PointerButton::Left,
        500,
        220,
        400,
        320,
    );
    assert_eq!(
        host.text(),
        "{\\frz270\\org(400,220)\\an5\\pos(320,180)}Turning text"
    );
    let before = render_geometry_ink(&without_tag(&host.text(), "\\frz"));
    let after = render_geometry_ink(&host.text());
    assert!(before.weight > 100.0);
    assert!(after.weight > 100.0);
    let cross = cross_of(&tool.overlay(&host));
    assert_eq!(cross, PointF::new(400.0, 220.0));
    expect_mapped_about(
        &before,
        &after,
        cross,
        |x, y| Affine2::about_rotate(x, y, -270.0),
        0.9,
    );
    let t = 270.0 * PI / 180.0;
    let dx = before.cx - 400.0;
    let dy = before.cy - 220.0;
    let ex = 400.0 + dx * t.cos() + dy * t.sin();
    let ey = 220.0 - dx * t.sin() + dy * t.cos();
    assert!(
        (after.cx - ex).abs() <= 1.0,
        "after.cx={} ex={} (before=({}, {}))",
        after.cx,
        ex,
        before.cx,
        before.cy
    );
    assert!(
        (after.cy - ey).abs() <= 1.0,
        "after.cy={} ey={} (before=({}, {}))",
        after.cy,
        ey,
        before.cx,
        before.cy
    );
    assert!(((after.max_x - after.min_x) - (before.max_y - before.min_y)).abs() <= 2.0);
    assert!(((after.max_y - after.min_y) - (before.max_x - before.min_x)).abs() <= 2.0);
}

// parity: VisualGeometry.ScaleKeepsTheAnchorTheArrowsStartFrom
#[test]
fn visual_geometry_scale_keeps_the_anchor_the_arrows_start_from() {
    let mut host = geometry_host("{\\an7\\pos(100,100)}Scaled text");
    let mut tool = ScaleTool::new();
    tool.reset(&mut host);
    assert_eq!(tool.from(), PointF::new(100.0, 100.0));
    drag(
        &mut tool,
        &mut host,
        PointerButton::Left,
        200,
        100,
        250,
        100,
    );
    assert_eq!(host.text(), "{\\fscx150\\an7\\pos(100,100)}Scaled text");
    let before = render_geometry_ink("{\\an7\\pos(100,100)}Scaled text");
    let after = render_geometry_ink(&host.text());
    let anchor = arrows_start_of(&tool.overlay(&host));
    assert_eq!(anchor, PointF::new(100.0, 100.0));
    expect_mapped_about(
        &before,
        &after,
        anchor,
        |x, y| Affine2::about_scale(x, y, 1.5, 1.0),
        0.8,
    );
    assert!(
        ((after.min_x - 100.0) - 1.5 * (before.min_x - 100.0)).abs() <= 1.0,
        "after.min_x={} before.min_x={}",
        after.min_x,
        before.min_x
    );
    assert!((after.min_y - before.min_y).abs() <= 1.0);
    assert!((after.max_y - before.max_y).abs() <= 1.0);
    assert!(((after.max_x - 100.0) - 1.5 * (before.max_x - 100.0)).abs() <= 1.5);

    drag(
        &mut tool,
        &mut host,
        PointerButton::Right,
        100,
        200,
        100,
        150,
    );
    assert_eq!(
        host.text(),
        "{\\fscy50\\fscx150\\an7\\pos(100,100)}Scaled text"
    );
    let flat = render_geometry_ink(&host.text());
    expect_mapped_about(
        &after,
        &flat,
        arrows_start_of(&tool.overlay(&host)),
        |x, y| Affine2::about_scale(x, y, 1.0, 0.5),
        0.8,
    );
    assert!(((flat.min_y - 100.0) - 0.5 * (after.min_y - 100.0)).abs() <= 1.0);
    assert!(((flat.max_y - 100.0) - 0.5 * (after.max_y - 100.0)).abs() <= 1.0);
    assert!((flat.min_x - after.min_x).abs() <= 1.0);
    assert!((flat.max_x - after.max_x).abs() <= 1.0);
}

// parity: VisualGeometry.ScaleAboutTheCentreForAn5
#[test]
fn visual_geometry_scale_about_the_centre_for_an5() {
    let mut host = geometry_host("{\\an5\\pos(320,180)}Centred");
    let mut tool = ScaleTool::new();
    tool.reset(&mut host);
    assert_eq!(tool.from(), PointF::new(320.0, 180.0));
    drag(
        &mut tool,
        &mut host,
        PointerButton::Middle,
        420,
        280,
        470,
        330,
    );
    assert_eq!(
        host.text(),
        "{\\fscy150\\fscx150\\an5\\pos(320,180)}Centred"
    );
    let before = render_geometry_ink("{\\an5\\pos(320,180)}Centred");
    let after = render_geometry_ink(&host.text());
    let anchor = arrows_start_of(&tool.overlay(&host));
    assert_eq!(anchor, PointF::new(320.0, 180.0));
    expect_mapped_about(
        &before,
        &after,
        anchor,
        |x, y| Affine2::about_scale(x, y, 1.5, 1.5),
        0.8,
    );
    assert!(
        (((after.min_x + after.max_x) / 2.0) - ((before.min_x + before.max_x) / 2.0)).abs() <= 1.0
    );
    assert!(
        (after.cx - before.cx).abs() <= 1.0,
        "after.cx={} before.cx={} (min..max before={}..{}, after={}..{})",
        after.cx,
        before.cx,
        before.min_x,
        before.max_x,
        after.min_x,
        after.max_x
    );
    assert!(((after.max_x - after.min_x) / (before.max_x - before.min_x) - 1.5).abs() <= 0.03);
}

// parity: VisualGeometry.RotationXYMirrorsAboutTheToolsOrigin
#[test]
fn visual_geometry_rotation_xy_mirrors_about_the_tools_origin() {
    let mut host = geometry_host("{\\an5\\pos(320,180)\\org(360,180)}Mirror");
    let mut tool = RotationXYTool::new();
    tool.reset(&mut host);
    assert_eq!(tool.org(), PointF::new(360.0, 180.0));
    drag(
        &mut tool,
        &mut host,
        PointerButton::Left,
        100,
        300,
        280,
        300,
    );
    assert_eq!(
        host.text(),
        "{\\fry180\\an5\\pos(320,180)\\org(360,180)}Mirror"
    );
    let before = render_geometry_ink("{\\an5\\pos(320,180)\\org(360,180)}Mirror");
    let after = render_geometry_ink(&host.text());
    let cross = cross_of(&tool.overlay(&host));
    assert_eq!(cross, PointF::new(360.0, 180.0));
    expect_mapped_about(
        &before,
        &after,
        cross,
        |x, y| Affine2::about_scale(x, y, -1.0, 1.0),
        0.9,
    );
    assert!((after.cx - (2.0 * 360.0 - before.cx)).abs() <= 1.0);
    assert!((after.cy - before.cy).abs() <= 1.0);
    assert!(((after.max_x - after.min_x) - (before.max_x - before.min_x)).abs() <= 2.0);
    let p = XYProjection {
        width: 640.0,
        height: 360.0,
        org: tool.org(),
        from: tool.org(),
        ..XYProjection::default()
    };
    let centre = project_xy(&p, 0.0, 0.0, 0.0).expect("projected centre");
    assert!((f64::from(centre.x) - 360.0).abs() <= 1e-3);
    assert!((f64::from(centre.y) - 180.0).abs() <= 1e-3);
}

const RATIOS: [Ratio; 3] = [
    Ratio {
        name: "half",
        frame_w: 640,
        frame_h: 360,
        script_w: 1280,
        script_h: 720,
        client_w: 640,
        client_h: 400,
    },
    Ratio {
        name: "wide",
        frame_w: 1280,
        frame_h: 720,
        script_w: 640,
        script_h: 480,
        client_w: 640,
        client_h: 400,
    },
    Ratio {
        name: "pillarbox",
        frame_w: 320,
        frame_h: 240,
        script_w: 1920,
        script_h: 1080,
        client_w: 800,
        client_h: 540,
    },
];

fn move_square_line(r: Ratio, placement: &str) -> String {
    let side = r.script_h / 12;
    format!("{{\\an5\\bord0\\shad0{placement}\\p1}}m 0 0 l {side} 0 {side} {side} 0 {side}")
}

struct MoveHandles {
    start: Option<(f64, f64)>,
    end: Option<(f64, f64)>,
    cross: Option<(f64, f64)>,
}

fn move_handles_of(o: &Overlay, host: &RenderHost) -> MoveHandles {
    let mut h = MoveHandles {
        start: None,
        end: None,
        cross: None,
    };
    for poly in &o.polygons {
        if poly.points.len() == 4 {
            h.start = Some(host.to_frame(PointF::new(
                (poly.points[0].x + poly.points[2].x) / 2.0,
                (poly.points[0].y + poly.points[2].y) / 2.0,
            )));
        }
    }
    for c in &o.circles {
        if c.filled {
            h.end = Some(host.to_frame(c.centre));
        }
    }
    let mut cross_x = None;
    let mut cross_y = None;
    for l in &o.lines {
        if l.from.y == l.to.y && (l.to.x - l.from.x - 30.0).abs() < 0.01 {
            cross_y = Some(l.from.y);
        } else if l.from.x == l.to.x && (l.to.y - l.from.y - 30.0).abs() < 0.01 {
            cross_x = Some(l.from.x);
        }
    }
    if let (Some(x), Some(y)) = (cross_x, cross_y) {
        h.cross = Some(host.to_frame(PointF::new(x, y)));
    }
    h
}

fn expect_handle_at(handle: Option<(f64, f64)>, ink: (f64, f64), label: &str) {
    let h = handle.unwrap_or_else(|| panic!("missing handle {label}"));
    assert!(
        (h.0 - ink.0).abs() <= 0.25,
        "{label} x {} vs libass {}",
        h.0,
        ink.0
    );
    assert!(
        (h.1 - ink.1).abs() <= 0.25,
        "{label} y {} vs libass {}",
        h.1,
        ink.1
    );
}

// parity: VisualMoveRender.HandlesSitWhereLibassDrawsTheMovingAnchor
#[test]
fn visual_move_handles_sit_where_libass_draws_the_moving_anchor() {
    let times = [1000, 1150, 1300, 1450, 1777, 1900, 2333, 2500, 2700, 2999];
    for r in RATIOS {
        let x1 = r.script_w / 4;
        let y1 = r.script_h * 3 / 10;
        let x2 = r.script_w * 7 / 10;
        let y2 = r.script_h * 13 / 20;
        let text = move_square_line(r, &format!("\\move({x1},{y1},{x2},{y2},300,1500)"));
        let script = ass_script(
            r.script_w,
            r.script_h,
            40,
            2,
            "0:00:01.00",
            "0:00:03.00",
            &text,
        );
        let mut host = RenderHost::new(r, &script, 1000);
        let mut tool = MoveTool::new();
        tool.selected(&mut host);
        tool.reset(&mut host);
        assert_eq!(tool.move_start(), 1300);
        assert_eq!(tool.move_end(), 2500);
        for t in times {
            host.time_ms = t;
            let frame = render_script(script.clone(), t, r.frame_w, r.frame_h);
            let centre = ink_centre(&frame).expect("rendered move square");
            let h = move_handles_of(&tool.overlay(&host), &host);
            expect_handle_at(h.cross, centre, &format!("{} cross @{t}", r.name));
            if t <= i64::from(tool.move_start()) {
                expect_handle_at(h.start, centre, &format!("{} start @{t}", r.name));
            }
            if t >= i64::from(tool.move_end()) {
                expect_handle_at(h.end, centre, &format!("{} end @{t}", r.name));
            }
            if t > i64::from(tool.move_start()) + 100 && t < i64::from(tool.move_end()) - 100 {
                let s = h.start.expect("start handle");
                let e = h.end.expect("end handle");
                assert!((s.0 - centre.0).hypot(s.1 - centre.1) > 2.0);
                assert!((e.0 - centre.0).hypot(e.1 - centre.1) > 2.0);
            }
        }
    }
}

// parity: VisualMoveRender.APosHoldsEveryHandleOnTheAnchor
#[test]
fn visual_move_a_pos_holds_every_handle_on_the_anchor() {
    for r in RATIOS {
        let text = move_square_line(
            r,
            &format!("\\pos({},{})", r.script_w * 3 / 5, r.script_h * 2 / 5),
        );
        let script = ass_script(
            r.script_w,
            r.script_h,
            40,
            2,
            "0:00:01.00",
            "0:00:03.00",
            &text,
        );
        let mut host = RenderHost::new(r, &script, 1000);
        let mut tool = MoveTool::new();
        tool.selected(&mut host);
        tool.reset(&mut host);
        for t in [1000, 2000, 2999] {
            host.time_ms = t;
            let frame = render_script(script.clone(), t, r.frame_w, r.frame_h);
            let centre = ink_centre(&frame).expect("rendered pos square");
            let h = move_handles_of(&tool.overlay(&host), &host);
            expect_handle_at(h.start, centre, &format!("{} start @{t}", r.name));
            expect_handle_at(h.end, centre, &format!("{} end @{t}", r.name));
            expect_handle_at(h.cross, centre, &format!("{} cross @{t}", r.name));
        }
    }
}

// parity: VisualMoveRender.AMoveWithoutTimesOrWithZeroTimesFollowsLibassOverTheWholeLine
#[test]
fn visual_move_without_times_or_with_zero_times_follows_libass_over_the_whole_line() {
    let times = [1000, 1040, 1333, 1777, 2000, 2500, 2960, 2999];
    for r in RATIOS {
        let x1 = r.script_w / 4;
        let y1 = r.script_h * 3 / 10;
        let x2 = r.script_w * 7 / 10;
        let y2 = r.script_h * 13 / 20;
        for times6 in ["", ",0,0"] {
            let text = move_square_line(r, &format!("\\move({x1},{y1},{x2},{y2}{times6})"));
            let script = ass_script(
                r.script_w,
                r.script_h,
                40,
                2,
                "0:00:01.00",
                "0:00:03.00",
                &text,
            );
            let mut host = RenderHost::new(r, &script, 1000);
            let mut tool = MoveTool::new();
            tool.selected(&mut host);
            tool.reset(&mut host);
            tool.reset(&mut host);
            assert_eq!(tool.move_start(), 1000);
            assert_eq!(tool.move_end(), 3000);
            for t in times {
                host.time_ms = t;
                let frame = render_script(script.clone(), t, r.frame_w, r.frame_h);
                let centre = ink_centre(&frame).expect("rendered untimed move");
                let h = move_handles_of(&tool.overlay(&host), &host);
                expect_handle_at(h.cross, centre, &format!("{} cross @{t}", r.name));
                if t == 1000 {
                    expect_handle_at(h.start, centre, &format!("{} start @{t}", r.name));
                }
                if t > 1100 && t < 2900 {
                    let s = h.start.expect("start handle");
                    let e = h.end.expect("end handle");
                    assert!((s.0 - centre.0).hypot(s.1 - centre.1) > 2.0);
                    assert!((e.0 - centre.0).hypot(e.1 - centre.1) > 2.0);
                }
            }
        }
    }
}

const PERSP_W: i32 = 320;
const PERSP_H: i32 = 180;

fn persp_style() -> StyleValues {
    StyleValues {
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"0".to_vec(),
        shadow: b"0".to_vec(),
        ..StyleValues::default()
    }
}

fn cross_2d(o: PointF, a: PointF, b: PointF) -> f64 {
    f64::from(a.x - o.x) * f64::from(b.y - o.y) - f64::from(a.y - o.y) * f64::from(b.x - o.x)
}

fn segment_distance(p: PointF, a: PointF, b: PointF) -> f64 {
    let dx = f64::from(b.x - a.x);
    let dy = f64::from(b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        ((f64::from(p.x - a.x) * dx + f64::from(p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (f64::from(p.x) - (f64::from(a.x) + t * dx)).hypot(f64::from(p.y) - (f64::from(a.y) + t * dy))
}

fn outside_quad(q: &Quad, p: PointF) -> f64 {
    let turn = if cross_2d(q[0], q[1], q[2]) > 0.0 {
        1.0
    } else {
        -1.0
    };
    let mut inside = true;
    for i in 0..4 {
        inside = inside && turn * cross_2d(q[i], q[(i + 1) % 4], p) >= 0.0;
    }
    if inside {
        return 0.0;
    }
    let mut d = 1e9_f64;
    for i in 0..4 {
        d = d.min(segment_distance(p, q[i], q[(i + 1) % 4]));
    }
    d
}

fn inside_quad(q: &Quad, p: PointF) -> f64 {
    if outside_quad(q, p) > 0.0 {
        return 0.0;
    }
    let mut d = 1e9_f64;
    for i in 0..4 {
        d = d.min(segment_distance(p, q[i], q[(i + 1) % 4]));
    }
    d
}

fn expect_ink_on_quad(text: &str, script_quad: &Quad, w: i32, h: i32) {
    let sx = f64::from(w) / f64::from(PERSP_W);
    let sy = f64::from(h) / f64::from(PERSP_H);
    let q = [
        PointF::new(
            (f64::from(script_quad[0].x) * sx) as f32,
            (f64::from(script_quad[0].y) * sy) as f32,
        ),
        PointF::new(
            (f64::from(script_quad[1].x) * sx) as f32,
            (f64::from(script_quad[1].y) * sy) as f32,
        ),
        PointF::new(
            (f64::from(script_quad[2].x) * sx) as f32,
            (f64::from(script_quad[2].y) * sy) as f32,
        ),
        PointF::new(
            (f64::from(script_quad[3].x) * sx) as f32,
            (f64::from(script_quad[3].y) * sy) as f32,
        ),
    ];
    let frame = render_script(
        ass_script(PERSP_W, PERSP_H, 20, 7, "0:00:00.00", "0:00:05.00", text),
        1000,
        w,
        h,
    );
    let px = frame.pixels.as_slice();
    let mut stray = 0;
    let mut faint = 0;
    let mut missing = 0;
    let mut inked = 0;
    let mut nearest = [1e9_f64; 4];
    let mut worst = 0.0_f64;
    for y in 0..h {
        for x in 0..w {
            let c = PointF::new(x as f32 + 0.5, y as f32 + 0.5);
            let a = if frame.empty || px.is_empty() {
                0
            } else {
                px[y as usize * frame.stride + x as usize * 4 + 3]
            };
            if a > 0 {
                inked += 1;
                let d = outside_quad(&q, c);
                worst = worst.max(d);
                if a > 127 && d > 1.0 {
                    stray += 1;
                }
                if d > 1.5 {
                    faint += 1;
                }
                for (i, k) in q.iter().enumerate() {
                    nearest[i] = nearest[i].min(f64::from(c.x - k.x).hypot(f64::from(c.y - k.y)));
                }
            } else if inside_quad(&q, c) > 1.0 {
                missing += 1;
            }
        }
    }
    assert!(inked > 50, "inked={inked} for {text}");
    assert_eq!(
        stray, 0,
        "stray ink up to {worst} px outside quad for {text}"
    );
    assert_eq!(
        faint, 0,
        "faint ink up to {worst} px outside quad for {text}"
    );
    assert_eq!(missing, 0, "missing interior ink for {text}");
    for (i, d) in nearest.iter().enumerate() {
        assert!(*d <= 1.0, "corner {i} nearest={d} for {text}");
    }
}

fn persp_line_with(t: &Transform, drawing: &str) -> String {
    let base = format!("{{\\an{}\\p1}}{drawing}", t.an);
    write_transform(&base, t, &persp_style(), None, false)
}

// parity: PerspectiveRender.TheTagsPaintTheQuad
#[test]
fn perspective_render_the_tags_paint_the_quad() {
    let drawing = "m 0 0 l 120 0 120 50 0 50";
    let bx = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(120.0, 50.0),
        ..BoxRect::default()
    };
    let cases = [
        (
            0.0,
            0.0,
            0.0,
            0.0,
            100.0,
            100.0,
            7,
            PointF::new(40.0, 30.0),
            PointF::new(40.0, 30.0),
        ),
        (
            20.0,
            30.0,
            0.0,
            0.0,
            100.0,
            100.0,
            7,
            PointF::new(100.0, 60.0),
            PointF::new(160.0, 85.0),
        ),
        (
            -25.0,
            15.0,
            10.0,
            0.2,
            110.0,
            90.0,
            5,
            PointF::new(160.0, 90.0),
            PointF::new(150.0, 80.0),
        ),
        (
            35.0,
            -20.0,
            -15.0,
            -0.15,
            90.0,
            120.0,
            2,
            PointF::new(170.0, 150.0),
            PointF::new(170.0, 110.0),
        ),
        (
            -10.0,
            40.0,
            170.0,
            0.0,
            100.0,
            100.0,
            9,
            PointF::new(260.0, 40.0),
            PointF::new(200.0, 70.0),
        ),
        (
            15.0,
            15.0,
            30.0,
            0.1,
            80.0,
            80.0,
            1,
            PointF::new(60.0, 140.0),
            PointF::new(100.0, 100.0),
        ),
    ];
    for (frx, fry, frz, fax, fscx, fscy, an, pos, org) in cases {
        let t = Transform {
            pos,
            org,
            frx,
            fry,
            frz,
            fax,
            fscx,
            fscy,
            an,
            ..Transform::default()
        };
        let text = persp_line_with(&t, drawing);
        for (w, h) in [(PERSP_W, PERSP_H), (2 * PERSP_W, 2 * PERSP_H)] {
            let quad = text_to_quad(&t, &bx, screen_z(PERSP_H, h));
            expect_ink_on_quad(&text, &quad, w, h);
        }
    }
}

// parity: PerspectiveRender.ADrawingAwayFromItsOrigin
#[test]
fn perspective_render_a_drawing_away_from_its_origin() {
    let drawing = "m 30 20 l 130 20 130 70 30 70";
    let bx = BoxRect {
        top_left: PointF::new(30.0, 20.0),
        bottom_right: PointF::new(130.0, 70.0),
        ..BoxRect::default()
    };
    for an in [7, 5, 3] {
        let t = Transform {
            frx: 20.0,
            fry: -25.0,
            fax: 0.1,
            an,
            pos: PointF::new(160.0, 90.0),
            org: PointF::new(150.0, 100.0),
            ..Transform::default()
        };
        let quad = text_to_quad(&t, &bx, screen_z(PERSP_H, PERSP_H));
        expect_ink_on_quad(&persp_line_with(&t, drawing), &quad, PERSP_W, PERSP_H);
    }
}

// parity: PerspectiveRender.ABaselineOffsetMovesTheBox
#[test]
fn perspective_render_a_baseline_offset_moves_the_box() {
    let drawing = "m 0 0 l 100 0 100 40 0 40";
    let offsets = [
        (
            "20",
            BoxRect {
                top_left: PointF::new(0.0, 0.0),
                bottom_right: PointF::new(100.0, 40.0),
                ..BoxRect::default()
            },
        ),
        (
            "50",
            BoxRect {
                top_left: PointF::new(0.0, 10.0),
                bottom_right: PointF::new(100.0, 50.0),
                line_height: 50.0,
            },
        ),
        (
            "-10",
            BoxRect {
                top_left: PointF::new(0.0, 0.0),
                bottom_right: PointF::new(100.0, 40.0),
                line_height: 50.0,
            },
        ),
    ];
    let style = persp_style();
    for (pbo, bx) in offsets {
        for an in [7, 5, 2] {
            let t = Transform {
                frx: 15.0,
                fry: -20.0,
                an,
                pos: PointF::new(160.0, 90.0),
                org: PointF::new(160.0, 90.0),
                ..Transform::default()
            };
            let base = format!("{{\\an{an}\\p1\\pbo{pbo}}}{drawing}");
            let text = write_transform(&base, &t, &style, None, false);
            let quad = text_to_quad(&t, &bx, screen_z(PERSP_H, PERSP_H));
            expect_ink_on_quad(&text, &quad, PERSP_W, PERSP_H);

            let from = Transform {
                an,
                ..Transform::default()
            };
            let found = quad_to_transform(
                &quad,
                &bx,
                OrgMode::Center,
                &from,
                screen_z(PERSP_H, PERSP_H),
            )
            .expect("quad_to_transform");
            let again = write_transform(&base, &found, &style, None, false);
            expect_ink_on_quad(&again, &quad, PERSP_W, PERSP_H);
        }
    }
}

// parity: PerspectiveRender.TheTagsFoundForAQuadPaintIt
#[test]
fn perspective_render_the_tags_found_for_a_quad_paint_it() {
    let drawing = "m 0 0 l 100 0 100 40 0 40";
    let bx = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(100.0, 40.0),
        ..BoxRect::default()
    };
    let quads = [
        [
            PointF::new(60.0, 40.0),
            PointF::new(220.0, 55.0),
            PointF::new(230.0, 130.0),
            PointF::new(50.0, 120.0),
        ],
        [
            PointF::new(100.0, 30.0),
            PointF::new(200.0, 40.0),
            PointF::new(260.0, 150.0),
            PointF::new(40.0, 140.0),
        ],
        [
            PointF::new(80.0, 60.0),
            PointF::new(240.0, 30.0),
            PointF::new(250.0, 110.0),
            PointF::new(90.0, 100.0),
        ],
    ];
    for quad in quads {
        for mode in [OrgMode::Center, OrgMode::NoFax] {
            for (w, h) in [(PERSP_W, PERSP_H), (2 * PERSP_W, 2 * PERSP_H)] {
                let from = Transform {
                    an: 7,
                    ..Transform::default()
                };
                let t = quad_to_transform(&quad, &bx, mode, &from, screen_z(PERSP_H, h))
                    .expect("quad_to_transform");
                expect_ink_on_quad(&persp_line_with(&t, drawing), &quad, w, h);
            }
        }
    }
}

const CLIP_W: i32 = 96;
const CLIP_H: i32 = 64;

fn clip_script(events: &str) -> Vec<u8> {
    format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {CLIP_W}\nPlayResY: {CLIP_H}\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
         MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{TEST_FONT_FAMILY},20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,\
         100,100,0,0,1,0,0,7,0,0,0,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    )
    .into_bytes()
}

fn clip_box_line(tags: &str) -> String {
    format!(
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{tags}{{\\pos(0,0)\\an7\\p1\\bord0\\shad0}}m 0 0 l 96 0 96 64 0 64{{\\p0}}\n"
    )
}

fn clip_render(events: &str) -> OverlayFrame {
    render_script(clip_script(events), 1000, CLIP_W, CLIP_H)
}

fn frame_alpha(frame: &OverlayFrame, x: i32, y: i32) -> u8 {
    let px = frame.pixels.as_slice();
    if frame.empty || px.is_empty() {
        0
    } else {
        px[y as usize * frame.stride + x as usize * 4 + 3]
    }
}

fn frame_painted(frame: &OverlayFrame, x: i32, y: i32) -> bool {
    frame_alpha(frame, x, y) > 127
}

fn frame_painted_box(frame: &OverlayFrame) -> Option<(i32, i32, i32, i32)> {
    let mut out: Option<(i32, i32, i32, i32)> = None;
    for y in 0..CLIP_H {
        for x in 0..CLIP_W {
            if frame_painted(frame, x, y) {
                out = Some(match out {
                    None => (x, y, x, y),
                    Some((l, t, r, b)) => (l.min(x), t.min(y), r.max(x), b.max(y)),
                });
            }
        }
    }
    out
}

fn clip_host(text: &str) -> RenderHost {
    let script = clip_script(&format!(
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{text}\n"
    ));
    let mut view = VideoView::default();
    view.set_client(CLIP_W, CLIP_H, 0);
    view.set_script(CLIP_W, CLIP_H);
    view.open(SourceGeometry {
        width: CLIP_W,
        height: CLIP_H,
        sar_num: 0,
        sar_den: 1,
    });
    let doc = SubtitleDocument::new(load_ass(&script).document);
    let first = doc.lines().next().expect("dialogue line").id;
    let mut session = DocumentSession::new(doc, false);
    session.set_selection(Selection {
        active: Some(first),
        selected: BTreeSet::from([first]),
        anchor: Some(first),
        extent: None,
    });
    RenderHost {
        view,
        session,
        gesture: None,
        time_ms: 1000,
        presets: default_shape_presets(),
    }
}

fn vector_path_of(pts: &[VectorPoint], frame: &VectorFrame) -> Vec<Vec<PointF>> {
    let mut out: Vec<Vec<PointF>> = Vec::new();
    let mut i = 0;
    while i < pts.len() {
        if pts[i].kind == 'm' || out.is_empty() {
            out.push(vec![frame.to_view(pts[i])]);
            i += 1;
        } else if pts[i].kind == 'b' && i + 2 < pts.len() {
            let last = *out.last().unwrap().last().unwrap();
            let control = [
                last,
                frame.to_view(pts[i]),
                frame.to_view(pts[i + 1]),
                frame.to_view(pts[i + 2]),
            ];
            let curve = flatten_curve(&control, false);
            out.last_mut().unwrap().extend_from_slice(&curve[1..]);
            i += 3;
        } else {
            out.last_mut().unwrap().push(frame.to_view(pts[i]));
            i += 1;
        }
    }
    out
}

fn path_inside(path: &[Vec<PointF>], x: f64, y: f64) -> bool {
    let mut winding = 0i32;
    for poly in path {
        for k in 0..poly.len() {
            let a = poly[k];
            let b = poly[(k + 1) % poly.len()];
            let (ax, ay) = (f64::from(a.x), f64::from(a.y));
            let (bx, by) = (f64::from(b.x), f64::from(b.y));
            if ay <= y {
                if by > y && (bx - ax) * (y - ay) - (x - ax) * (by - ay) > 0.0 {
                    winding += 1;
                }
            } else if by <= y && (bx - ax) * (y - ay) - (x - ax) * (by - ay) < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

fn distance_to_path(path: &[Vec<PointF>], x: f64, y: f64) -> f64 {
    let mut best = 1e9_f64;
    for poly in path {
        for k in 0..poly.len() {
            let a = poly[k];
            let b = poly[(k + 1) % poly.len()];
            let (ax, ay) = (f64::from(a.x), f64::from(a.y));
            let (bx, by) = (f64::from(b.x), f64::from(b.y));
            let dx = bx - ax;
            let dy = by - ay;
            let len = dx * dx + dy * dy;
            let t = if len > 0.0 {
                (((x - ax) * dx + (y - ay) * dy) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            best = best.min((x - (ax + t * dx)).hypot(y - (ay + t * dy)));
        }
    }
    best
}

fn expect_clip_follows_path(frame: &OverlayFrame, path: &[Vec<PointF>], inverse: bool) {
    let mut checked = 0;
    for y in 0..CLIP_H {
        for x in 0..CLIP_W {
            let cx = f64::from(x) + 0.5;
            let cy = f64::from(y) + 0.5;
            if distance_to_path(path, cx, cy) < 1.0 {
                continue;
            }
            checked += 1;
            assert_eq!(
                frame_painted(frame, x, y),
                path_inside(path, cx, cy) != inverse,
                "pixel {x},{y}"
            );
        }
    }
    assert!(checked > CLIP_W * CLIP_H / 2);
}

fn expect_paint_follows_path(frame: &OverlayFrame, path: &[Vec<PointF>]) {
    let mut checked = 0;
    let mut inside_count = 0;
    for y in 0..CLIP_H {
        for x in 0..CLIP_W {
            let cx = f64::from(x) + 0.5;
            let cy = f64::from(y) + 0.5;
            if distance_to_path(path, cx, cy) < 1.0 {
                continue;
            }
            checked += 1;
            let expected = path_inside(path, cx, cy);
            if expected {
                inside_count += 1;
            }
            assert_eq!(frame_painted(frame, x, y), expected, "pixel {x},{y}");
        }
    }
    assert!(checked > CLIP_W * CLIP_H / 2);
    assert!(inside_count > 20);
}

// parity: ClipRender.RectangleShowsWhatTheOutlineEncloses
#[test]
fn clip_render_rectangle_shows_what_the_outline_encloses() {
    let mut host = clip_host("{\\clip(10,8,70,40)}x");
    let mut tool = RectangleClipTool::new();
    tool.reset(&mut host);
    let o = tool.overlay(&host);
    assert_eq!(o.lines.len(), 4);
    let left = o.lines[0].from.x as i32;
    let top = o.lines[0].from.y as i32;
    let right = o.lines[2].from.x as i32;
    let bottom = o.lines[2].from.y as i32;
    assert_eq!(left, 10);
    assert_eq!(right, 69);
    let clipped = clip_render(&clip_box_line(&put_rectangle(
        String::new(),
        10,
        8,
        70,
        40,
        false,
    )));
    let inverse = clip_render(&clip_box_line(&put_rectangle(
        String::new(),
        10,
        8,
        70,
        40,
        true,
    )));
    for y in 0..CLIP_H {
        for x in 0..CLIP_W {
            let inside = x >= left && x <= right && y >= top && y <= bottom;
            assert_eq!(frame_painted(&clipped, x, y), inside, "clipped {x},{y}");
            assert_eq!(frame_painted(&inverse, x, y), !inside, "inverse {x},{y}");
        }
    }
}

// parity: ClipRender.VectorShowsWhatThePathEncloses
#[test]
fn clip_render_vector_shows_what_the_path_encloses() {
    let mut host =
        clip_host("{\\clip(m 8 8 l 50 6 b 70 10 80 40 60 56 l 10 50 m 70 4 l 92 4 92 20 70 20)}x");
    let mut tool = VectorClipTool::new();
    tool.reset(&mut host);
    let path = vector_path_of(&tool.editor().points, &tool.frame(&host));
    assert_eq!(path.len(), 2);
    let body = tool.body();
    expect_clip_follows_path(
        &clip_render(&clip_box_line(&format!("{{\\clip({body})}}"))),
        &path,
        false,
    );
    expect_clip_follows_path(
        &clip_render(&clip_box_line(&format!("{{\\iclip({body})}}"))),
        &path,
        true,
    );
}

// parity: ClipRender.ClipScaleDividesTheCoordinates
#[test]
fn clip_render_clip_scale_divides_the_coordinates() {
    let mut host = clip_host("{\\clip(3,m 40 40 l 320 40 320 200 40 200)}x");
    let mut tool = VectorClipTool::new();
    tool.reset(&mut host);
    assert_eq!(tool.vector_scale(), 3);
    assert_eq!(tool.frame(&host).coeff_w, 4.0);
    let path = vector_path_of(&tool.editor().points, &tool.frame(&host));
    assert_eq!(path[0][1], PointF::new(80.0, 10.0));
    expect_clip_follows_path(
        &clip_render(&clip_box_line(&format!("{{\\clip({})}}", tool.body()))),
        &path,
        false,
    );
}

// parity: ClipRender.MaskDarkensWhatTheClipHides
#[test]
fn clip_render_mask_darkens_what_the_clip_hides() {
    let mut host = clip_host("{\\clip(m 20 10 l 80 10 80 50 20 50)}x");
    let mut tool = VectorClipTool::new();
    tool.reset(&mut host);
    let lines = tool.preview_lines(&host);
    assert_eq!(lines.len(), 1);
    let text = String::from_utf8_lossy(&lines[0].text);
    let mask = clip_render(&format!(
        "Dialogue: 2147483647,0:00:00.00,0:00:05.00,Default,,0,0,0,,{text}\n"
    ));
    assert_eq!(frame_alpha(&mask, 50, 30), 0);
    assert!((i32::from(frame_alpha(&mask, 5, 5)) - 0x88).abs() <= 2);
    assert!((i32::from(frame_alpha(&mask, 90, 60)) - 0x88).abs() <= 2);
}

fn drawing_dialogue(text: &str) -> String {
    format!("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{text}\n")
}

fn drag_drawing_shape(
    host: &mut RenderHost,
    tool: &mut DrawingTool,
    preset: i32,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
) -> (PointF, PointF) {
    tool.reset(host);
    tool.set_option("shape", preset, host);
    tool.pointer(
        &Pointer {
            kind: PointerKind::Press,
            x: x1,
            y: y1,
            button: PointerButton::Left,
            left_down: true,
            ..Pointer::default()
        },
        host,
    );
    tool.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: (x1 + x2) / 2,
            y: (y1 + y2) / 2,
            left_down: true,
            ..Pointer::default()
        },
        host,
    );
    tool.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: x2,
            y: y2,
            left_down: true,
            ..Pointer::default()
        },
        host,
    );
    let o = tool.overlay(host);
    tool.pointer(
        &Pointer {
            kind: PointerKind::Release,
            x: x2,
            y: y2,
            button: PointerButton::Left,
            ..Pointer::default()
        },
        host,
    );
    assert_eq!(o.lines.len(), 4);
    (o.lines[0].from, o.lines[2].from)
}

// parity: DrawingRender.PointsAreDrawnWhereLibassPaintsTheDrawing
#[test]
fn drawing_render_points_are_drawn_where_libass_paints_the_drawing() {
    let body = "m 0 0 l 40 0 40 20 b 30 30 10 30 0 20";
    let cases = [
        "\\an7\\pos(10,8)\\p1",
        "\\an5\\pos(48,32)\\p1",
        "\\an2\\pos(48,50)\\p1",
        "\\an3\\pos(90,60)\\p1",
        "\\an9\\pos(90,4)\\p1",
        "\\an4\\pos(4,32)\\p1",
        "\\an7\\pos(10,8)\\p2",
        "\\an7\\pos(10,8)\\fscx150\\fscy50\\p1",
        "\\an5\\pos(48,32)\\fscx75\\fscy200\\p1",
    ];
    for tags in cases {
        let shape = if tags.contains("\\p2") {
            "m 0 0 l 80 0 80 40 b 60 60 20 60 0 40"
        } else {
            body
        };
        let text = format!("{{\\bord0\\shad0{tags}}}{shape}");
        let mut host = clip_host(&text);
        let mut tool = DrawingTool::new();
        tool.reset(&mut host);
        let path = vector_path_of(&tool.editor().points, &tool.frame(&host));
        expect_paint_follows_path(&clip_render(&drawing_dialogue(&text)), &path);
    }
}

// parity: DrawingRender.AnEditedPointIsPaintedWhereTheToolMovedIt
#[test]
fn drawing_render_an_edited_point_is_painted_where_the_tool_moved_it() {
    let initial = "{\\bord0\\shad0\\an5\\pos(48,32)\\p1}m 0 0 l 40 0 40 20 0 20";
    let mut host = clip_host(initial);
    let mut tool = DrawingTool::new();
    tool.editor_mut().mode = 0;
    tool.reset(&mut host);
    let second = tool.frame(&host).to_view(tool.editor().points[1]);
    let (x, y) = (second.x as i32, second.y as i32);
    tool.pointer(
        &Pointer {
            kind: PointerKind::Press,
            x,
            y,
            button: PointerButton::Left,
            left_down: true,
            ..Pointer::default()
        },
        &mut host,
    );
    tool.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: x + 10,
            y: y - 6,
            left_down: true,
            ..Pointer::default()
        },
        &mut host,
    );
    tool.pointer(
        &Pointer {
            kind: PointerKind::Release,
            x: x + 10,
            y: y - 6,
            button: PointerButton::Left,
            ..Pointer::default()
        },
        &mut host,
    );
    assert_ne!(host.text(), initial);
    tool.reset(&mut host);
    let path = vector_path_of(&tool.editor().points, &tool.frame(&host));
    expect_paint_follows_path(&clip_render(&drawing_dialogue(&host.text())), &path);
}

// parity: DrawingRender.ShapesFillTheRectangleTheToolShows
#[test]
fn drawing_render_shapes_fill_the_rectangle_the_tool_shows() {
    for preset in 1..=5 {
        let mut host = clip_host("{\\an7\\pos(0,0)\\bord0\\shad0}");
        let mut tool = DrawingTool::new();
        let (from, to) = drag_drawing_shape(&mut host, &mut tool, preset, 12, 8, 52, 40);
        assert!(to.y <= (CLIP_H - 4) as f32);
        let inset_x = if preset == 2 {
            f64::from(to.x - from.x) * 13.75 / 310.0
        } else {
            0.0
        };
        let inset_y = if preset == 2 {
            f64::from(to.y - from.y) * 13.75 / 310.0
        } else {
            0.0
        };
        let frame = clip_render(&drawing_dialogue(&host.text()));
        let (l, t, r, b) = frame_painted_box(&frame).expect("painted shape box");
        assert!((f64::from(l) - (f64::from(from.x) + 1.0 + inset_x)).abs() <= 1.0);
        assert!((f64::from(t) - (f64::from(from.y) + 1.0 + inset_y)).abs() <= 1.0);
        assert!((f64::from(r + 1) - (f64::from(to.x) + 1.0 - inset_x)).abs() <= 1.0);
        assert!((f64::from(b + 1) - (f64::from(to.y) + 1.0 - inset_y)).abs() <= 1.0);
        tool.set_option("shape", 0, &mut host);
        let path = vector_path_of(&tool.editor().points, &tool.frame(&host));
        expect_paint_follows_path(&clip_render(&drawing_dialogue(&host.text())), &path);
    }
}

// parity: DrawingRender.AShapeTakenFromALineIsPaintedInTheRectangle
#[test]
fn drawing_render_a_shape_taken_from_a_line_is_painted_in_the_rectangle() {
    let line = "{\\an7\\pos(0,0)\\p1}m 0 0 l 30 0 30 10 10 10 10 30 0 30";
    let mut edition = ShapesEdition::new(default_shape_presets(), 0);
    edition.add_shape("", Tier::Mine);
    assert!(edition.take_from_line(line));
    let mut host = clip_host("{\\an7\\pos(0,0)\\bord0\\shad0}");
    host.presets = edition.presets().to_vec();
    let mut tool = DrawingTool::new();
    let (from, to) = drag_drawing_shape(&mut host, &mut tool, 6, 20, 8, 80, 56);
    let frame = clip_render(&drawing_dialogue(&host.text()));
    let (l, t, r, b) = frame_painted_box(&frame).expect("taken shape box");
    assert!((f64::from(l) - (f64::from(from.x) + 1.0)).abs() <= 1.0);
    assert!((f64::from(t) - (f64::from(from.y) + 1.0)).abs() <= 1.0);
    assert!((f64::from(r + 1) - (f64::from(to.x) + 1.0)).abs() <= 1.0);
    assert!((f64::from(b + 1) - (f64::from(to.y) + 1.0)).abs() <= 1.0);
    assert!(frame_painted(&frame, from.x as i32 + 4, from.y as i32 + 4));
    assert!(!frame_painted(&frame, to.x as i32 - 4, to.y as i32 - 4));
}
