use gpui::{
    App, CursorStyle, Hsla, PathBuilder, Pixels, Point, Rgba, SharedString, Size, TextAlign,
    TextRun, Window, WindowTextSystem, point, px, rgba, size,
};
use hikari_seams::VideoViewport;
use hikari_theme::{UiFont, points_to_px};
use hikari_visual_tools::{
    Overlay, OverlayCircle, OverlayLine, OverlayPolygon, OverlayText, PointD, PointF, PointerShape,
    SourceGeometry, VideoView,
};

const CIRCLE_KAPPA: f32 = 0.552_284_8;

#[inline]
pub fn argb_to_rgba(argb: u32) -> Rgba {
    rgba(argb.rotate_left(8))
}

#[inline]
pub fn argb_has_ink(argb: u32) -> bool {
    (argb >> 24) != 0
}

#[inline]
pub fn pointer_shape_to_cursor(shape: PointerShape) -> CursorStyle {
    match shape {
        PointerShape::Arrow => CursorStyle::Arrow,
        PointerShape::SizeWE => CursorStyle::ResizeLeftRight,
        PointerShape::SizeNS => CursorStyle::ResizeUpDown,
        PointerShape::SizeNWSE => CursorStyle::ResizeUpLeftDownRight,
        PointerShape::SizeNESW => CursorStyle::ResizeUpRightDownLeft,
        PointerShape::Sizing => CursorStyle::ClosedHand,
    }
}

pub fn sync_video_view(view: &mut VideoView, viewport: &VideoViewport) {
    let dpr = f64::from(viewport.scale_factor).max(1.0);
    view.set_device_pixel_ratio(dpr);
    view.set_script(
        viewport.script_width.round().max(1.0) as i32,
        viewport.script_height.round().max(1.0) as i32,
    );
    let stage_w = (viewport.stage_rect.width * dpr).round().max(1.0) as i32;
    let stage_h = (viewport.stage_rect.height * dpr).round().max(1.0) as i32;
    view.set_client(stage_w, stage_h, 0);
    if viewport.video_width > 0 && viewport.video_height > 0 {
        view.open(SourceGeometry {
            width: viewport.video_width,
            height: viewport.video_height,
            sar_num: viewport.sar_num.max(1),
            sar_den: viewport.sar_den.max(1),
        });
        let picture = viewport.image_rect;
        let shown = (picture.height / picture.width) as f32;
        if picture.is_valid() && (shown / view.own_aspect_ratio() - 1.0).abs() > 1e-4 {
            view.set_aspect_ratio(shown);
        }
        let pan = PointD::new(viewport.pan.x * dpr, viewport.pan.y * dpr);
        view.show_at(viewport.zoom, pan);
    } else {
        view.close();
    }
}

#[inline]
fn to_stage(p: PointF, origin_x: f32, origin_y: f32, inv_dpr: f32) -> Point<Pixels> {
    point(px(origin_x + p.x * inv_dpr), px(origin_y + p.y * inv_dpr))
}

fn paint_polygon(
    poly: &OverlayPolygon,
    unit: f32,
    origin_x: f32,
    origin_y: f32,
    inv_dpr: f32,
    window: &mut Window,
) {
    if poly.points.len() < 2 {
        return;
    }
    if argb_has_ink(poly.fill) && poly.points.len() >= 3 {
        let mut builder = PathBuilder::fill();
        add_contour(
            &mut builder,
            &poly.points,
            origin_x,
            origin_y,
            inv_dpr,
            true,
        );
        for hole in &poly.more {
            if hole.len() >= 3 {
                add_contour(&mut builder, hole, origin_x, origin_y, inv_dpr, true);
            }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, argb_to_rgba(poly.fill));
        }
    }
    if argb_has_ink(poly.border) {
        let stroke_w = px((1.5 * unit * inv_dpr).max(1.0));
        let mut builder = PathBuilder::stroke(stroke_w);
        add_contour(
            &mut builder,
            &poly.points,
            origin_x,
            origin_y,
            inv_dpr,
            poly.points.len() >= 3,
        );
        for hole in &poly.more {
            if hole.len() >= 2 {
                add_contour(
                    &mut builder,
                    hole,
                    origin_x,
                    origin_y,
                    inv_dpr,
                    hole.len() >= 3,
                );
            }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, argb_to_rgba(poly.border));
        }
    }
}

fn add_contour(
    builder: &mut PathBuilder,
    pts: &[PointF],
    origin_x: f32,
    origin_y: f32,
    inv_dpr: f32,
    close: bool,
) {
    if pts.is_empty() {
        return;
    }
    builder.move_to(to_stage(pts[0], origin_x, origin_y, inv_dpr));
    for &p in &pts[1..] {
        builder.line_to(to_stage(p, origin_x, origin_y, inv_dpr));
    }
    if close {
        builder.close();
    }
}

fn paint_line(line: &OverlayLine, origin_x: f32, origin_y: f32, inv_dpr: f32, window: &mut Window) {
    if !argb_has_ink(line.argb) {
        return;
    }
    let width = px((line.width * inv_dpr).max(1.0));
    let mut builder = PathBuilder::stroke(width);
    builder.move_to(to_stage(line.from, origin_x, origin_y, inv_dpr));
    builder.line_to(to_stage(line.to, origin_x, origin_y, inv_dpr));
    if let Ok(path) = builder.build() {
        window.paint_path(path, argb_to_rgba(line.argb));
    }
}

fn paint_circle(
    circle: &OverlayCircle,
    unit: f32,
    origin_x: f32,
    origin_y: f32,
    inv_dpr: f32,
    window: &mut Window,
) {
    if !argb_has_ink(circle.argb) || circle.radius <= 0.0 {
        return;
    }
    let cx = origin_x + circle.centre.x * inv_dpr;
    let cy = origin_y + circle.centre.y * inv_dpr;
    let r = circle.radius * inv_dpr;
    let k = r * CIRCLE_KAPPA;
    let mut builder = if circle.filled {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px((1.5 * unit * inv_dpr).max(1.0)))
    };
    builder.move_to(point(px(cx + r), px(cy)));
    builder.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + k)),
        point(px(cx + k), px(cy + r)),
    );
    builder.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - k), px(cy + r)),
        point(px(cx - r), px(cy + k)),
    );
    builder.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - k)),
        point(px(cx - k), px(cy - r)),
    );
    builder.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + k), px(cy - r)),
        point(px(cx + r), px(cy - k)),
    );
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, argb_to_rgba(circle.argb));
    }
}

/// qt-final's label font: bold, four points above the program font.
pub(crate) struct LabelFont {
    font: gpui::Font,
    size: Pixels,
    line_height: Pixels,
}

impl LabelFont {
    pub(crate) fn current(cx: &App) -> Self {
        let program = UiFont::current(cx);
        let size = px(points_to_px(program.points + 4.0));
        Self {
            line_height: program.text_line_height(size, cx),
            font: gpui::font(program.family).bold(),
            size,
        }
    }

    pub(crate) fn measure(&self, text: &str, cx: &App) -> Size<Pixels> {
        let run = self.run(text, Hsla::default());
        let line = WindowTextSystem::new(cx.text_system().clone()).shape_line(
            SharedString::from(text.replace('\n', " ")),
            self.size,
            &[run],
            None,
        );
        size(line.width(), self.line_height)
    }

    fn run(&self, text: &str, color: Hsla) -> TextRun {
        TextRun {
            len: text.len(),
            font: self.font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }
}

const AROUND: [(f32, f32); 8] = [
    (-1.0, -1.0),
    (0.0, -1.0),
    (1.0, -1.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 1.0),
    (0.0, 1.0),
    (1.0, 1.0),
];

fn paint_text(
    item: &OverlayText,
    origin_x: f32,
    origin_y: f32,
    inv_dpr: f32,
    window: &mut Window,
    cx: &mut App,
) {
    if item.text.is_empty() || !argb_has_ink(item.argb) {
        return;
    }
    let label = LabelFont::current(cx);
    let (font_size, line_height) = if item.pixel_size > 0 {
        let size = px((item.pixel_size as f32 * inv_dpr).max(9.0));
        (size, UiFont::current(cx).text_line_height(size, cx))
    } else {
        (label.size, label.line_height)
    };
    let x = origin_x + item.rect.left as f32 * inv_dpr;
    let y = origin_y + item.rect.top as f32 * inv_dpr;
    let ink: Hsla = argb_to_rgba(item.argb).into();

    for (idx, line) in item.text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let top = y + idx as f32 * f32::from(line_height);
        let mut draw = |color: Hsla, places: &[(f32, f32)]| {
            let shaped = window.text_system().shape_line(
                SharedString::from(line),
                font_size,
                &[label.run(line, color)],
                None,
            );
            for (dx, dy) in places {
                let at = point(px(x + dx), px(top + dy));
                let _ = shaped.paint(at, line_height, TextAlign::Left, None, window, cx);
            }
        };
        if item.outline {
            draw(gpui::black(), &AROUND);
        }
        draw(ink, &[(0.0, 0.0)]);
    }
}

/// Paints a GPUI-free [`Overlay`] onto the video canvas stage using [`VideoViewport`].
pub fn paint_overlay(
    overlay: &Overlay,
    viewport: &VideoViewport,
    window: &mut Window,
    cx: &mut App,
) {
    let inv_dpr = 1.0 / viewport.scale_factor.max(1.0);
    let origin_x = viewport.stage_rect.x as f32;
    let origin_y = viewport.stage_rect.y as f32;
    let unit = overlay.unit.max(1.0);

    for poly in &overlay.polygons {
        if !poly.above {
            paint_polygon(poly, unit, origin_x, origin_y, inv_dpr, window);
        }
    }
    for line in &overlay.lines {
        paint_line(line, origin_x, origin_y, inv_dpr, window);
    }
    for circle in &overlay.circles {
        paint_circle(circle, unit, origin_x, origin_y, inv_dpr, window);
    }
    for poly in &overlay.polygons {
        if poly.above {
            paint_polygon(poly, unit, origin_x, origin_y, inv_dpr, window);
        }
    }
    for text in &overlay.texts {
        paint_text(text, origin_x, origin_y, inv_dpr, window, cx);
    }
}
