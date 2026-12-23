use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, ContentMask, Corners, Hsla, ImgResourceLoader, InteractiveElement as _,
    IntoElement, Modifiers, MouseButton, ParentElement as _, PathBuilder, Pixels, Point,
    RenderImage, Resource, SharedString, StatefulInteractiveElement as _, Styled as _, TextRun,
    Window, accesskit, canvas, div, fill, point, px, size,
};
use hikari_shell::controls::{BODY_TEXT, ControlColours, rgba};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::Colour;
use serde_json::{Map, Value, json};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};

use super::values::{ass_colour, flag, items, number, text};
use crate::package_files::package_image;

const SMALL_TEXT: f32 = BODY_TEXT - 2.0;
const DEFAULT_WIDTH: f32 = 200.0;
const DEFAULT_HEIGHT: f32 = 100.0;
const LINE_HEIGHT: f32 = 20.0;
const MAX_COORDINATE: f64 = 100_000.0;
const MAX_DASHES: f32 = 20_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Role(Role),
    Literal(Colour),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Accent,
    Text,
    Muted,
    Line,
    Danger,
    Warning,
    Success,
    Panel,
    Field,
}

impl Ink {
    fn read(op: &Value, key: &str) -> Option<Self> {
        let role = match text(op, key) {
            "" => return None,
            "accent" => Role::Accent,
            "text" => Role::Text,
            "muted" => Role::Muted,
            "line" => Role::Line,
            "danger" => Role::Danger,
            "warning" => Role::Warning,
            "success" => Role::Success,
            "panel" => Role::Panel,
            "field" => Role::Field,
            literal => {
                let c = ass_colour(literal);
                return Some(Self::Literal(Colour::from_rgba(c.r, c.g, c.b, 255 - c.a)));
            }
        };
        Some(Self::Role(role))
    }

    fn colour(self, cx: &App) -> Hsla {
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let colour = match self {
            Self::Literal(colour) => colour,
            Self::Role(Role::Accent) => roles.accent(),
            Self::Role(Role::Text) => roles.text(),
            Self::Role(Role::Muted) => roles.muted(),
            Self::Role(Role::Line) => roles.line(),
            Self::Role(Role::Danger) => roles.danger(),
            Self::Role(Role::Warning) => roles.warning(),
            Self::Role(Role::Success) => roles.success(),
            Self::Role(Role::Panel) => roles.panel(),
            Self::Role(Role::Field) => roles.field(),
        };
        colour_to_rgba(colour).into()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug)]
enum Shape {
    Rect(Area, f32),
    Ellipse(Area),
    Lines(Vec<(f32, f32)>, bool),
    Path(Vec<SimplePathSegment>),
    Text {
        x: f32,
        y: f32,
        text: SharedString,
        align: f32,
        size: f32,
    },
    Image(Area, Option<Arc<Path>>),
}

#[derive(Debug)]
struct DrawOp {
    shape: Shape,
    fill: Option<Ink>,
    stroke: Option<Ink>,
    width: f32,
    dash: Vec<Pixels>,
}

/// A `canvas` widget's operations, read once for each tree the plugin renders.
#[derive(Debug, Default)]
pub(crate) struct Drawing(Vec<DrawOp>);

fn bounded(value: f64) -> f32 {
    value.clamp(-MAX_COORDINATE, MAX_COORDINATE) as f32
}

fn coordinate(op: &Value, key: &str) -> f32 {
    bounded(number(op, key).unwrap_or_default())
}

fn length(shape: &Shape) -> f32 {
    let Shape::Lines(points, _) = shape else {
        return 0.0;
    };
    let steps = points.windows(2);
    steps
        .map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1))
        .sum()
}

fn area(op: &Value) -> Area {
    Area {
        x: coordinate(op, "x"),
        y: coordinate(op, "y"),
        w: coordinate(op, "w"),
        h: coordinate(op, "h"),
    }
}

fn one_line(text: &str) -> SharedString {
    text.replace(['\n', '\r'], " ").into()
}

fn read_shape(op: &Value, package_root: &Path) -> Option<Shape> {
    Some(match text(op, "op") {
        "rect" => Shape::Rect(area(op), coordinate(op, "radius")),
        "ellipse" => Shape::Ellipse(area(op)),
        "line" => Shape::Lines(
            vec![
                (coordinate(op, "x1"), coordinate(op, "y1")),
                (coordinate(op, "x2"), coordinate(op, "y2")),
            ],
            false,
        ),
        "polyline" => {
            let numbers: Vec<f32> = items(op, "points")
                .iter()
                .map(|v| bounded(v.as_f64().unwrap_or_default()))
                .collect();
            let pairs = numbers.as_chunks::<2>().0;
            let points = pairs.iter().map(|&[x, y]| (x, y)).collect();
            Shape::Lines(points, flag(op, "closed"))
        }
        "path" => Shape::Path(
            SimplifyingPathParser::from(text(op, "d"))
                .map_while(Result::ok)
                .collect(),
        ),
        "text" => Shape::Text {
            x: coordinate(op, "x"),
            y: coordinate(op, "y"),
            text: one_line(text(op, "text")),
            align: match text(op, "align") {
                "center" => 0.5,
                "right" => 1.0,
                _ => 0.0,
            },
            size: if text(op, "size") == "small" {
                SMALL_TEXT
            } else {
                BODY_TEXT
            },
        },
        "image" => Shape::Image(area(op), package_image(package_root, text(op, "src"))),
        _ => return None,
    })
}

impl Drawing {
    pub(crate) fn read(node: &Value, package_root: &Path) -> Self {
        let mut dashes_left = MAX_DASHES;
        let ops = items(node, "draw").iter().filter_map(|op| {
            let shape = read_shape(op, package_root)?;
            let pattern = items(op, "dash")
                .iter()
                .map(|v| v.as_f64().unwrap_or_default());
            let mut dash: Vec<Pixels> = pattern.map(|v| px(v as f32)).collect();
            if !dash.is_empty() {
                let one = f32::from(dash.iter().copied().fold(px(0.0), |a, b| a + b));
                let dashes = length(&shape) / one;
                if dashes <= dashes_left {
                    dashes_left -= dashes;
                } else {
                    dash.clear();
                }
            }
            let is_line = text(op, "op") == "line";
            Some(DrawOp {
                shape,
                fill: Ink::read(op, "fill").filter(|_| !is_line),
                stroke: Ink::read(op, "stroke"),
                width: number(op, "width").map_or(1.0, bounded),
                dash,
            })
        });
        Self(ops.collect())
    }

    fn images(&self) -> impl Iterator<Item = &Arc<Path>> {
        self.0.iter().filter_map(|op| match &op.shape {
            Shape::Image(_, source) => source.as_ref(),
            _ => None,
        })
    }

    fn paint(&self, bounds: Bounds<Pixels>, images: &[Image], window: &mut Window, cx: &mut App) {
        let mask = Some(ContentMask { bounds });
        window.with_content_mask(mask, |window| {
            let outlines_literals = ControlColours::active(cx).high_contrast;
            for op in &self.0 {
                op.paint(bounds.origin, outlines_literals, images, window, cx);
            }
        });
    }
}

type Image = (Arc<Path>, Arc<RenderImage>);

fn trace(shape: &Shape, origin: Point<Pixels>, path: &mut PathBuilder) {
    let at = |x: f32, y: f32| origin + point(px(x), px(y));
    let corner = |path: &mut PathBuilder, rx: f32, ry: f32, to| {
        path.arc_to(point(px(rx), px(ry)), px(0.0), false, true, to);
    };
    match shape {
        Shape::Rect(Area { x, y, w, h }, radius) => {
            let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
            path.move_to(at(x + r, *y));
            path.line_to(at(x + w - r, *y));
            corner(path, r, r, at(x + w, y + r));
            path.line_to(at(x + w, y + h - r));
            corner(path, r, r, at(x + w - r, y + h));
            path.line_to(at(x + r, y + h));
            corner(path, r, r, at(*x, y + h - r));
            path.line_to(at(*x, y + r));
            corner(path, r, r, at(x + r, *y));
            path.close();
        }
        Shape::Ellipse(Area { x, y, w, h }) => {
            let (rx, ry) = (w / 2.0, h / 2.0);
            path.move_to(at(*x, y + ry));
            corner(path, rx, ry, at(x + w, y + ry));
            corner(path, rx, ry, at(*x, y + ry));
            path.close();
        }
        Shape::Lines(points, closed) => {
            for (i, (x, y)) in points.iter().enumerate() {
                if i == 0 {
                    path.move_to(at(*x, *y));
                } else {
                    path.line_to(at(*x, *y));
                }
            }
            if *closed {
                path.close();
            }
        }
        Shape::Path(segments) => {
            let at = |x: f64, y: f64| at(bounded(x), bounded(y));
            for segment in segments {
                match *segment {
                    SimplePathSegment::MoveTo { x, y } => path.move_to(at(x, y)),
                    SimplePathSegment::LineTo { x, y } => path.line_to(at(x, y)),
                    SimplePathSegment::CurveTo {
                        x1,
                        y1,
                        x2,
                        y2,
                        x,
                        y,
                    } => path.cubic_bezier_to(at(x, y), at(x1, y1), at(x2, y2)),
                    SimplePathSegment::Quadratic { x1, y1, x, y } => {
                        path.curve_to(at(x, y), at(x1, y1));
                    }
                    SimplePathSegment::ClosePath => path.close(),
                }
            }
        }
        Shape::Text { .. } | Shape::Image(..) => {}
    }
}

impl DrawOp {
    fn paint(
        &self,
        origin: Point<Pixels>,
        outlines_literals: bool,
        images: &[Image],
        window: &mut Window,
        cx: &mut App,
    ) {
        let text_ink = Ink::Role(Role::Text);
        match &self.shape {
            Shape::Text {
                x,
                y,
                text,
                align,
                size,
            } => {
                let run = TextRun {
                    len: text.len(),
                    font: window.text_style().font(),
                    color: self.fill.unwrap_or(text_ink).colour(cx),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text.clone(), px(*size), &[run], None);
                let height = px(LINE_HEIGHT);
                let baseline = (height - line.ascent - line.descent) / 2.0 + line.ascent;
                let at = origin + point(px(*x) - line.width * *align, px(*y) - baseline);
                let _ = line.paint(at, height, gpui::TextAlign::Left, None, window, cx);
            }
            Shape::Image(Area { x, y, w, h }, source) => {
                let loaded = source
                    .as_ref()
                    .and_then(|source| images.iter().find(|(path, _)| path == source));
                if let Some((_, image)) = loaded {
                    let at = Bounds::new(origin + point(px(*x), px(*y)), size(px(*w), px(*h)));
                    let _ =
                        window.paint_image(at, at, Corners::default(), Arc::clone(image), 0, false);
                }
            }
            shape => {
                if let Some(ink) = self.fill {
                    self.paint_fill(shape, ink.colour(cx), origin, window);
                }
                let outline = matches!(self.fill, Some(Ink::Literal(_))) && outlines_literals;
                if let Some(ink) = self.stroke.or(outline.then_some(text_ink)) {
                    let mut path = PathBuilder::stroke(px(self.width));
                    if !self.dash.is_empty() {
                        path = path.dash_array(&self.dash);
                    }
                    trace(shape, origin, &mut path);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, ink.colour(cx));
                    }
                }
            }
        }
    }

    fn paint_fill(&self, shape: &Shape, ink: Hsla, origin: Point<Pixels>, window: &mut Window) {
        if let Shape::Rect(Area { x, y, w, h }, radius) = shape {
            let at = Bounds::new(origin + point(px(*x), px(*y)), size(px(*w), px(*h)));
            window.paint_quad(fill(at, ink).corner_radii(px(*radius)));
            return;
        }
        let mut path = PathBuilder::fill();
        trace(shape, origin, &mut path);
        if let Ok(path) = path.build() {
            window.paint_path(path, ink);
        }
    }
}

const QT_SHIFT: u32 = 0x0200_0000;
const QT_CONTROL: u32 = 0x0400_0000;
const QT_ALT: u32 = 0x0800_0000;
const QT_META: u32 = 0x1000_0000;

fn modifier_bits(modifiers: Modifiers) -> u32 {
    [
        (modifiers.shift, QT_SHIFT),
        (modifiers.control, QT_CONTROL),
        (modifiers.alt, QT_ALT),
        (modifiers.platform, QT_META),
    ]
    .into_iter()
    .filter_map(|(held, bit)| held.then_some(bit))
    .sum()
}

fn button_bit(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
        MouseButton::Navigate(_) => 0,
    }
}

#[derive(Default)]
struct Pointer {
    bounds: Cell<Bounds<Pixels>>,
    buttons: Cell<u32>,
    entered: Cell<bool>,
}

impl Pointer {
    fn event(&self, kind: &str, at: Point<Pixels>, modifiers: Modifiers) -> Map<String, Value> {
        let at = at - self.bounds.get().origin;
        let event = json!({
            "kind": "pointer",
            "type": kind,
            "x": f32::from(at.x).round() as i64,
            "y": f32::from(at.y).round() as i64,
            "buttons": self.buttons.get(),
            "modifiers": modifier_bits(modifiers),
        });
        event.as_object().cloned().unwrap_or_default()
    }
}

pub(crate) type PointerHandler = Rc<dyn Fn(Map<String, Value>, &mut App)>;

pub(crate) fn canvas_widget(
    id: SharedString,
    node: &Value,
    drawing: Rc<Drawing>,
    enabled: bool,
    on_pointer: PointerHandler,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let c = ControlColours::active(cx);
    let pointer = window
        .use_keyed_state(id.clone(), cx, |_, _| Rc::new(Pointer::default()))
        .read(cx)
        .clone();
    let height = number(node, "height").map_or(DEFAULT_HEIGHT, |h| h as f32);
    let hover = flag(node, "hover");
    let recorder = Rc::clone(&pointer);
    let images: Rc<RefCell<Vec<Image>>> = Rc::default();
    let loaded = Rc::clone(&images);
    let painted = Rc::clone(&drawing);
    let mut surface = div()
        .id(id)
        .role(accesskit::Role::GraphicsDocument)
        .aria_label(SharedString::from(text(node, "name").to_owned()))
        .aria_description(SharedString::from(text(node, "description").to_owned()))
        .relative()
        .flex_none()
        .h(px(height))
        .child(
            canvas(
                move |bounds, window, cx| {
                    recorder.bounds.set(bounds);
                    for source in drawing.images() {
                        let resource = Resource::Path(Arc::clone(source));
                        if let Some(Ok(image)) =
                            window.use_asset::<ImgResourceLoader>(&resource, cx)
                        {
                            loaded.borrow_mut().push((Arc::clone(source), image));
                        }
                    }
                },
                move |bounds, (), window, cx| {
                    painted.paint(bounds, &images.borrow(), window, cx);
                },
            )
            .absolute()
            .size_full(),
        );
    surface = match number(node, "width") {
        Some(width) => surface.w(px(width as f32)),
        None => surface.w_full().min_w(px(DEFAULT_WIDTH)),
    };
    if let Some(tip) = node.get("tip").filter(|tip| tip.is_object()) {
        surface = surface.child(
            div()
                .absolute()
                .left(px(coordinate(tip, "x").max(0.0)))
                .top(px(coordinate(tip, "y").max(0.0)))
                .px(px(6.0))
                .py(px(3.0))
                .bg(rgba(c.raised))
                .border_1()
                .border_color(rgba(c.line))
                .text_color(rgba(c.text))
                .child(SharedString::from(text(tip, "text").to_owned())),
        );
    }
    if !enabled {
        return surface;
    }
    let (press, press_at) = (Rc::clone(&on_pointer), Rc::clone(&pointer));
    let (release, release_at) = (Rc::clone(&on_pointer), Rc::clone(&pointer));
    let (moved, moved_at) = (Rc::clone(&on_pointer), Rc::clone(&pointer));
    let (left, left_at) = (on_pointer, pointer);
    surface = surface
        .on_any_mouse_down(move |event, _, cx| {
            let bit = button_bit(event.button);
            press_at.buttons.set(press_at.buttons.get() | bit);
            press_at.entered.set(true);
            press(press_at.event("press", event.position, event.modifiers), cx);
            cx.stop_propagation();
        })
        .on_mouse_move(move |event, _, cx| {
            if hover || moved_at.buttons.get() != 0 {
                moved_at.entered.set(true);
                moved(moved_at.event("move", event.position, event.modifiers), cx);
            }
        })
        .on_hover(move |inside, _, cx| {
            if !inside && left_at.entered.replace(false) {
                let event = json!({"kind": "pointer", "type": "leave"});
                left(event.as_object().cloned().unwrap_or_default(), cx);
            }
        });
    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        let (on_release, at) = (Rc::clone(&release), Rc::clone(&release_at));
        let report = move |position, modifiers, cx: &mut App| {
            let held = at.buttons.get();
            if held & button_bit(button) != 0 {
                at.buttons.set(held & !button_bit(button));
                on_release(at.event("release", position, modifiers), cx);
            }
        };
        let outside = report.clone();
        surface = surface
            .on_mouse_up(button, move |event, _, cx| {
                report(event.position, event.modifiers, cx);
            })
            .on_mouse_up_out(button, move |event, _, cx| {
                outside(event.position, event.modifiers, cx);
            });
    }
    surface
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tiny_dash_on_a_long_line_is_drawn_solid() {
        let line = |dash: f64| json!({"op": "line", "x1": 0, "y1": 0, "x2": 1e300, "y2": 0, "stroke": "line", "dash": [dash, dash]});
        let node = json!({"draw": [line(1e-9), line(0.0), line(50.0)]});
        let drawing = Drawing::read(&node, Path::new("/plugin"));
        let dashed: Vec<bool> = drawing.0.iter().map(|op| !op.dash.is_empty()).collect();
        assert_eq!(dashed, [false, false, true]);
    }
}
