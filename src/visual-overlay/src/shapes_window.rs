use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity, FillOptions,
    FillRule, FocusHandle, Focusable, HighlightStyle, Hsla, IntoElement, KeyDownEvent, Keystroke,
    LineJoin, PathBuilder, PathStyle, Pixels, Point, Render, Rgba, SharedString, Stateful,
    StrokeOptions, StyledText, Subscription, Window, WindowId as GpuiWindowId, canvas, div, point,
    prelude::*, px, size,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandRegistry, DialogContent, DialogWindowSpec, I18nHandle, Modality, colour_to_rgba,
    open_dialog_window,
};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{
    ShapeNameCheck, ShapesEdition, Tier, default_shape_presets, script::line_text,
};

use crate::dialog_kit::{DialogHandle, push_button};
use crate::host::editable_session_entity;
use crate::views::{translate, translate_count};
use crate::widgets::{
    BoundsCell, MenuEntry, Palette, below, bounds_probe, icon, popup_menu, tip_builder, tool_button,
};
use crate::window_tools::{ToolDialog, dialog_opened, open_dialog, shell_of, visual_tools};

pub(crate) fn register(reg: &mut CommandRegistry) {
    let _ = reg;
}

pub(crate) fn close_shapes_editor(shell: WindowId, cx: &mut App) {
    if let Some(open) = open_dialog(shell, ToolDialog::Shapes, cx) {
        open.reject(cx);
    }
}

fn current_edition(shell: WindowId, cx: &mut App) -> ShapesEdition {
    visual_tools(shell, cx).update(cx, |tools, cx| {
        let row = tools.shape_editor_row(cx);
        ShapesEdition::new(tools.shape_presets().to_vec(), row)
    })
}

pub(crate) fn new_inspector_shapes(
    shell: WindowId,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ShapesWindow> {
    let edition = current_edition(shell, cx);
    cx.new(|cx| {
        ShapesWindow::new_with_host(
            shell,
            edition,
            Host::Inspector,
            Rc::default(),
            Some(window),
            cx,
        )
    })
}

/// Opens qt-final's "Edit shapes" window for the Drawing tool's presets, or raises it when open.
pub fn open_shapes_editor(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if crate::fullscreen_typesetting::is_active(shell, cx) {
        return crate::fullscreen_typesetting::open_tool(
            shell,
            crate::fullscreen_typesetting::FullscreenToolKind::Shapes,
            cx,
        );
    }
    crate::fullscreen_typesetting::clear_tool(shell, cx);
    if let Some(open) = open_dialog(shell, ToolDialog::Shapes, cx) {
        open.raise(cx);
        return true;
    }
    let edition = current_edition(shell, cx);
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| ShapesWindow::new(shell, edition, handle.clone(), cx));
    let enter = handle.clone();
    let mut spec = DialogWindowSpec::new(
        "shapesEdition",
        translate(cx, "visual-tools-edit-shapes-ecc46347"),
    );
    spec.modality = Modality::None;
    spec.resizable = true;
    spec.smallest_width = Some(px(WINDOW_WIDTH));
    spec.smallest_height = Some(px(WINDOW_HEIGHT));
    spec.initial_focus = Some(view.read(cx).list_focus.clone());
    spec.default_button = Some(view.read(cx).close_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(handle) = enter.borrow().clone() {
            handle.accept(cx);
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::Shapes, opened, cx);
    true
}

const WINDOW_WIDTH: f32 = 989.0;
const WINDOW_HEIGHT: f32 = 516.0;
const LIST_WIDTH: f32 = 220.0;
const LIST_HEIGHT: f32 = 420.0;
const PREVIEW_WIDTH: f32 = 280.0;
const ROW_HEIGHT: f32 = 30.0;

const STEP_IDS: [&str; 12] = [
    "visual-tools-rename-shape",
    "visual-tools-edit-drawing",
    "visual-tools-change-scaling",
    "visual-tools-new-shape",
    "visual-tools-duplicate-shape",
    "visual-tools-delete-shape",
    "visual-tools-take-drawing-from-line",
    "visual-tools-replace-shape",
    "visual-tools-restore-default-shapes-e33a3bc2",
    "visual-tools-undo-all-changes",
    "visual-tools-copy-shape",
    "visual-tools-move-shape",
];

fn step_text(step: i32, cx: &App) -> SharedString {
    usize::try_from(step)
        .ok()
        .and_then(|i| STEP_IDS.get(i))
        .map(|id| translate(cx, id))
        .unwrap_or_default()
}

fn format_arg(cx: &App, id: &'static str, arg: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", arg.to_owned());
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &args))
        .unwrap_or_else(|| id.to_owned())
}

fn format_size(cx: &App, w: f64, h: f64) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", format!("{}", w.round()));
    args.set("arg2", format!("{}", h.round()));
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format("visual-tools-text-171f7429", &args))
        .unwrap_or_default()
}

fn active_line_text(shell: WindowId, cx: &App) -> String {
    let Some(entity) = editable_session_entity(shell, cx) else {
        return String::new();
    };
    let session = entity.read(cx);
    let Some(active) = session.selection().active else {
        return String::new();
    };
    session
        .document()
        .line(active)
        .map(|line| line_text(line))
        .unwrap_or_default()
}

fn default_names() -> Vec<String> {
    default_shape_presets()
        .into_iter()
        .map(|p| p.name)
        .collect()
}

type P = (f64, f64);

#[derive(Clone, Copy)]
enum Seg {
    Move(P),
    Line(P),
    Cubic(P, P, P),
    Close,
}

#[derive(Clone, Default)]
struct Outline {
    segs: Vec<Seg>,
    bounds: Option<(f64, f64, f64, f64)>,
}

impl Outline {
    fn note(&mut self, p: P) {
        self.bounds = Some(match self.bounds {
            None => (p.0, p.1, p.0, p.1),
            Some((x0, y0, x1, y1)) => (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1)),
        });
    }

    fn push(&mut self, seg: Seg) {
        match seg {
            Seg::Move(p) | Seg::Line(p) => self.note(p),
            Seg::Cubic(a, b, c) => {
                self.note(a);
                self.note(b);
                self.note(c);
            }
            Seg::Close => {}
        }
        self.segs.push(seg);
    }

    /// x, y, width and height of the drawing, zero when it has no points.
    fn rect(&self) -> (f64, f64, f64, f64) {
        self.bounds
            .map_or((0.0, 0.0, 0.0, 0.0), |(x0, y0, x1, y1)| {
                (x0, y0, x1 - x0, y1 - y0)
            })
    }

    fn spline(&mut self, spline: &mut Vec<P>, close: bool) {
        if close && spline.len() >= 3 {
            let head = [spline[0], spline[1], spline[2]];
            spline.extend(head);
        }
        let mut i = 0;
        while i + 3 < spline.len() {
            let (a, b, c, d) = (spline[i], spline[i + 1], spline[i + 2], spline[i + 3]);
            if i == 0 {
                self.push(Seg::Line((
                    (a.0 + 4.0 * b.0 + c.0) / 6.0,
                    (a.1 + 4.0 * b.1 + c.1) / 6.0,
                )));
            }
            self.push(Seg::Cubic(
                ((2.0 * b.0 + c.0) / 3.0, (2.0 * b.1 + c.1) / 3.0),
                ((b.0 + 2.0 * c.0) / 3.0, (b.1 + 2.0 * c.1) / 3.0),
                ((b.0 + 4.0 * c.0 + d.0) / 6.0, (b.1 + 4.0 * c.1 + d.1) / 6.0),
            ));
            i += 1;
        }
        spline.clear();
    }
}

struct Reader {
    out: Outline,
    command: char,
    numbers: Vec<f64>,
    pen: P,
    spline: Vec<P>,
}

impl Reader {
    fn flush(&mut self) {
        let pairs = self.numbers.len() / 2;
        let nums = std::mem::take(&mut self.numbers);
        let at = |i: usize| (nums[2 * i], nums[2 * i + 1]);
        let c = self.command;
        if c != 'p' && c != 'c' {
            self.out.spline(&mut self.spline, false);
        }
        if (c == 'm' || c == 'n') && pairs > 0 {
            self.out.push(Seg::Move(at(0)));
            for i in 1..pairs {
                self.out.push(Seg::Line(at(i)));
            }
        } else if c == 'l' {
            for i in 0..pairs {
                self.out.push(Seg::Line(at(i)));
            }
        } else if c == 's' || (c == 'p' && !self.spline.is_empty()) {
            if c == 's' {
                self.spline.push(self.pen);
            }
            for i in 0..pairs {
                self.spline.push(at(i));
            }
        } else if c == 'b' {
            let mut i = 0;
            while i + 2 < pairs {
                self.out.push(Seg::Cubic(at(i), at(i + 1), at(i + 2)));
                i += 3;
            }
        } else if c == 'c' {
            self.out.spline(&mut self.spline, true);
            self.out.push(Seg::Close);
        }
        if pairs > 0 && c != 'c' {
            self.pen = at(pairs - 1);
        }
    }
}

/// The ASS drawing as libass reads it: `s`/`p` as a uniform cubic B-spline, unknown tokens skipped.
fn outline(drawing: &str) -> Outline {
    let mut r = Reader {
        out: Outline::default(),
        command: '\0',
        numbers: Vec::new(),
        pen: (0.0, 0.0),
        spline: Vec::new(),
    };
    for token in drawing.split_whitespace() {
        let mut chars = token.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && "mnlbspc".contains(c)
        {
            r.flush();
            r.command = c;
            continue;
        }
        if let Ok(v) = token.parse::<f64>()
            && v.is_finite()
        {
            r.numbers.push(v);
        }
    }
    r.flush();
    let mut spline = std::mem::take(&mut r.spline);
    r.out.spline(&mut spline, false);
    r.out
}

#[derive(Clone, Copy)]
struct Mapper {
    view: (f64, f64, f64, f64),
    scale: f64,
    dx: f64,
    dy: f64,
}

impl Mapper {
    fn new(view: (f64, f64, f64, f64), bounds: Bounds<Pixels>) -> Self {
        let w = f64::from(f32::from(bounds.size.width));
        let h = f64::from(f32::from(bounds.size.height));
        let (_, _, vw, vh) = view;
        let scale = if vw > 0.0 || vh > 0.0 {
            let sx = if vw > 0.0 { w / vw } else { f64::INFINITY };
            let sy = if vh > 0.0 { h / vh } else { f64::INFINITY };
            sx.min(sy)
        } else {
            1.0
        };
        Self {
            view,
            scale,
            dx: f64::from(f32::from(bounds.origin.x)) + (w - vw * scale) / 2.0,
            dy: f64::from(f32::from(bounds.origin.y)) + (h - vh * scale) / 2.0,
        }
    }

    fn x(&self, x: f64) -> f64 {
        self.dx + (x - self.view.0) * self.scale
    }

    fn y(&self, y: f64) -> f64 {
        self.dy + (y - self.view.1) * self.scale
    }

    fn at(&self, p: P) -> Point<Pixels> {
        point(px(self.x(p.0) as f32), px(self.y(p.1) as f32))
    }
}

fn trace(outline: &Outline, map: &Mapper, mut builder: PathBuilder) -> Option<gpui::Path> {
    let mut open = false;
    let mut pen = map.at((0.0, 0.0));
    for seg in &outline.segs {
        match *seg {
            Seg::Move(p) => {
                pen = map.at(p);
                builder.move_to(pen);
                open = true;
            }
            Seg::Line(p) => {
                if !open {
                    builder.move_to(pen);
                    open = true;
                }
                pen = map.at(p);
                builder.line_to(pen);
            }
            Seg::Cubic(a, b, c) => {
                if !open {
                    builder.move_to(pen);
                    open = true;
                }
                pen = map.at(c);
                builder.cubic_bezier_to(pen, map.at(a), map.at(b));
            }
            Seg::Close => {
                if open {
                    builder.close();
                    open = false;
                }
            }
        }
    }
    builder.build().ok()
}

fn paint_outline(
    outline: &Outline,
    map: &Mapper,
    fill: Rgba,
    stroke: Rgba,
    stroke_width: f32,
    window: &mut Window,
) {
    if outline.segs.is_empty() {
        return;
    }
    let filled = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }));
    if let Some(path) = trace(outline, map, filled) {
        window.paint_path(path, Hsla::from(fill));
    }
    let stroked =
        PathBuilder::stroke(px(stroke_width)).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: stroke_width,
            line_join: LineJoin::Round,
            ..Default::default()
        }));
    if let Some(path) = trace(outline, map, stroked) {
        window.paint_path(path, Hsla::from(stroke));
    }
}

fn thumbnail(outline: Rc<Outline>, p: &Palette) -> impl IntoElement {
    let (fill, stroke) = (p.select, p.text);
    let (x, y, w, h) = outline.rect();
    let view = (x - w * 0.08, y - h * 0.08, w * 1.16, h * 1.16);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            paint_outline(
                &outline,
                &Mapper::new(view, bounds),
                fill,
                stroke,
                1.0,
                window,
            );
        },
    )
    .w(px(20.0))
    .h(px(20.0))
    .flex_shrink_0()
}

fn preview_view(rect: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let (bx, by, bw, bh) = rect;
    let span = bw.max(bh).max(1.0) * 1.5;
    let (cx, cy) = (bx + bw / 2.0, by + bh / 2.0);
    let x0 = (cx - span / 2.0).min(-span * 0.12);
    let x1 = (cx + span / 2.0).max(span * 0.12);
    let y0 = (cy - span / 2.0).min(-span * 0.12);
    let y1 = (cy + span / 2.0).max(span * 0.12);
    let s = (x1 - x0).max(y1 - y0);
    (x0, y0, s, s)
}

fn paint_preview(
    outline: &Outline,
    show: bool,
    p: &Palette,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let view = preview_view(outline.rect());
    let map = Mapper::new(view, bounds);
    let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let mut grid = p.line;
    grid.a *= 0.6;
    if view.2 > 0.0 && view.2 / 50.0 <= 80.0 {
        let mut g = (view.0 / 50.0).ceil() * 50.0;
        while g <= view.0 + view.2 {
            let x = map.x(g) as f32;
            window.paint_quad(gpui::fill(
                Bounds::new(point(px(x), px(oy)), size(px(1.0), px(bh))),
                Hsla::from(grid),
            ));
            g += 50.0;
        }
        let mut g = (view.1 / 50.0).ceil() * 50.0;
        while g <= view.1 + view.3 {
            let y = map.y(g) as f32;
            window.paint_quad(gpui::fill(
                Bounds::new(point(px(ox), px(y)), size(px(bw), px(1.0))),
                Hsla::from(grid),
            ));
            g += 50.0;
        }
    }
    if show {
        paint_outline(outline, &map, p.select, p.accent, 2.0, window);
    }
    let (zx, zy) = (map.x(0.0) as f32, map.y(0.0) as f32);
    window.paint_quad(gpui::fill(
        Bounds::new(point(px(zx - 8.0), px(zy - 0.5)), size(px(16.0), px(1.0))),
        Hsla::from(p.danger),
    ));
    window.paint_quad(gpui::fill(
        Bounds::new(point(px(zx - 0.5), px(zy - 8.0)), size(px(1.0), px(16.0))),
        Hsla::from(p.danger),
    ));
    window.paint_quad(gpui::quad(
        Bounds::new(point(px(zx - 3.0), px(zy - 3.0)), size(px(6.0), px(6.0))),
        px(3.0),
        gpui::transparent_black(),
        px(1.0),
        p.danger,
        gpui::BorderStyle::Solid,
    ));
}

#[derive(Default)]
struct Field {
    text: String,
    caret: usize,
    all: bool,
}

enum FieldKey {
    Edited,
    Moved,
    Ignored,
}

impl Field {
    fn set(&mut self, text: &str) {
        text.clone_into(&mut self.text);
        self.caret = self.text.len();
        self.all = false;
    }

    fn select_all(&mut self) {
        self.all = !self.text.is_empty();
        self.caret = self.text.len();
    }

    fn take_selection(&mut self) -> bool {
        if !self.all {
            return false;
        }
        self.text.clear();
        self.caret = 0;
        self.all = false;
        true
    }

    fn insert(&mut self, s: &str) {
        self.take_selection();
        self.text.insert_str(self.caret, s);
        self.caret += s.len();
    }

    fn prev(&self) -> usize {
        self.text[..self.caret]
            .char_indices()
            .last()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.caret..]
            .char_indices()
            .nth(1)
            .map_or(self.text.len(), |(i, _)| self.caret + i)
    }

    fn key(&mut self, ks: &Keystroke, multiline: bool, cx: &mut App) -> FieldKey {
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        match ks.key.as_str() {
            "a" if ctrl => {
                self.select_all();
                FieldKey::Moved
            }
            "c" | "x" if ctrl => {
                if !self.all {
                    return FieldKey::Moved;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(self.text.clone()));
                if ks.key == "x" {
                    self.take_selection();
                    return FieldKey::Edited;
                }
                FieldKey::Moved
            }
            "v" if ctrl => {
                let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
                    return FieldKey::Moved;
                };
                let text = if multiline {
                    text
                } else {
                    text.replace(['\r', '\n'], " ")
                };
                self.insert(&text);
                FieldKey::Edited
            }
            "backspace" => {
                if !self.take_selection() {
                    if self.caret == 0 {
                        return FieldKey::Moved;
                    }
                    let prev = self.prev();
                    self.text.replace_range(prev..self.caret, "");
                    self.caret = prev;
                }
                FieldKey::Edited
            }
            "delete" => {
                if !self.take_selection() {
                    if self.caret >= self.text.len() {
                        return FieldKey::Moved;
                    }
                    let next = self.next();
                    self.text.replace_range(self.caret..next, "");
                }
                FieldKey::Edited
            }
            "left" => {
                self.all = false;
                self.caret = self.prev();
                FieldKey::Moved
            }
            "right" => {
                self.all = false;
                self.caret = self.next();
                FieldKey::Moved
            }
            "home" => {
                self.all = false;
                self.caret = 0;
                FieldKey::Moved
            }
            "end" => {
                self.all = false;
                self.caret = self.text.len();
                FieldKey::Moved
            }
            "enter" if multiline => {
                self.insert("\n");
                FieldKey::Edited
            }
            _ => {
                let plain = !ctrl && !ks.modifiers.alt;
                match ks.key_char.as_deref() {
                    Some(ch) if plain && !ch.is_empty() && !ch.chars().any(char::is_control) => {
                        self.insert(ch);
                        FieldKey::Edited
                    }
                    _ => FieldKey::Ignored,
                }
            }
        }
    }

    fn styled(&self, focused: bool, p: &Palette) -> StyledText {
        if !focused {
            return StyledText::new(SharedString::from(self.text.clone()));
        }
        if self.all {
            let len = self.text.len();
            return StyledText::new(SharedString::from(self.text.clone())).with_highlights([(
                0..len,
                HighlightStyle {
                    background_color: Some(Hsla::from(p.select)),
                    ..Default::default()
                },
            )]);
        }
        let mut shown = self.text.clone();
        shown.insert(self.caret, '▏');
        let caret = self.caret..self.caret + '▏'.len_utf8();
        StyledText::new(SharedString::from(shown)).with_highlights([(
            caret,
            HighlightStyle {
                color: Some(Hsla::from(p.accent)),
                ..Default::default()
            },
        )])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Window,
    Inspector,
}

enum Ask {
    Replace(String),
    Restore,
}

/// qt-final `ShapesEditionDialog`: the Drawing tool's shape presets, edited live with undo.
pub struct ShapesWindow {
    shell: WindowId,
    host: Host,
    handle: DialogHandle,
    focus: FocusHandle,
    list_focus: FocusHandle,
    name_focus: FocusHandle,
    text_focus: FocusHandle,
    close_focus: FocusHandle,
    edition: ShapesEdition,
    published: u64,
    name: Field,
    name_error: String,
    taken: String,
    text: Field,
    text_error: String,
    more_at: Option<Point<Pixels>>,
    more_cell: BoundsCell,
    ask: Option<Ask>,
    blur_window: Option<GpuiWindowId>,
    _subs: Vec<Subscription>,
}

impl Focusable for ShapesWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ShapesWindow {
    fn new(
        shell: WindowId,
        edition: ShapesEdition,
        handle: DialogHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_host(shell, edition, Host::Window, handle, None, cx)
    }

    fn new_with_host(
        shell: WindowId,
        edition: ShapesEdition,
        host: Host,
        handle: DialogHandle,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_focus = cx.focus_handle();
        let text_focus = cx.focus_handle();
        let (blur_window, subs) = match window {
            Some(window) => (
                Some(window.window_handle().window_id()),
                vec![
                    cx.on_blur(&name_focus, window, |this, _, cx| this.name_left(cx)),
                    cx.on_blur(&text_focus, window, |this, _, cx| this.text_left(cx)),
                ],
            ),
            None => (None, Vec::new()),
        };
        let published = edition.revision();
        let mut this = Self {
            shell,
            host,
            handle,
            focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            name_focus,
            text_focus,
            close_focus: cx.focus_handle().tab_stop(true),
            edition,
            published,
            name: Field::default(),
            name_error: String::new(),
            taken: String::new(),
            text: Field::default(),
            text_error: String::new(),
            more_at: None,
            more_cell: BoundsCell::default(),
            ask: None,
            blur_window,
            _subs: subs,
        };
        this.show_fields(cx);
        this
    }

    fn ensure_blur_subs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        if self.blur_window != Some(id) {
            self.blur_window = Some(id);
            self._subs = vec![
                cx.on_blur(&self.name_focus, window, |this, _, cx| this.name_left(cx)),
                cx.on_blur(&self.text_focus, window, |this, _, cx| this.text_left(cx)),
            ];
        }
    }

    pub(crate) fn first_focus(&self) -> FocusHandle {
        self.list_focus.clone()
    }

    fn is_column(&self) -> bool {
        self.host == Host::Inspector
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.host {
            Host::Window => {
                if let Some(handle) = self.handle.borrow().clone() {
                    handle.accept(cx);
                }
            }
            Host::Inspector => crate::fullscreen_typesetting::close_tool(self.shell, window, cx),
        }
    }

    fn show_fields(&mut self, cx: &mut Context<Self>) {
        let current = self.edition.current().clone();
        self.name.set(&current.name);
        self.name_error.clear();
        self.text.set(&current.shape);
        self.text_error.clear();
        cx.notify();
    }

    fn kept(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.edition.revision() == self.published {
            return;
        }
        self.published = self.edition.revision();
        let presets = self.edition.presets().to_vec();
        let renamed = self.edition.renamed().to_vec();
        visual_tools(self.shell, cx).update(cx, |tools, cx| {
            tools.apply_shape_edition(presets, &renamed, cx);
        });
    }

    fn set_name(&mut self, cx: &mut Context<Self>) -> ShapeNameCheck {
        if self.name.text == self.edition.current().name {
            return ShapeNameCheck::Ok;
        }
        let mut taken = String::new();
        let check = self.edition.set_name(&self.name.text, Some(&mut taken));
        self.taken = taken;
        if check == ShapeNameCheck::Ok {
            self.kept(cx);
        }
        check
    }

    fn name_typed(&mut self, cx: &mut Context<Self>) {
        self.name_error = match self.set_name(cx) {
            ShapeNameCheck::Ok => String::new(),
            ShapeNameCheck::Empty => translate(cx, "visual-tools-type-a-name").to_string(),
            ShapeNameCheck::Separator => {
                translate(cx, "visual-tools-a-name-can-t-contain-5cb8a0e7").to_string()
            }
            ShapeNameCheck::Taken => {
                format_arg(cx, "visual-tools-another-shape-is-named-press", &self.taken)
            }
        };
        cx.notify();
    }

    fn name_left(&mut self, cx: &mut Context<Self>) {
        if self.ask.is_some() || self.name_error.is_empty() {
            self.edition.end_typing();
            return;
        }
        if self.set_name(cx) != ShapeNameCheck::Taken {
            self.show_fields(cx);
            return;
        }
        self.ask = Some(Ask::Replace(self.name.text.clone()));
        cx.notify();
    }

    fn text_typed(&mut self, cx: &mut Context<Self>) {
        if self.text.text == self.edition.current().shape {
            return;
        }
        if self.edition.set_shape(&self.text.text) {
            self.text_error.clear();
            self.kept(cx);
        } else if self.text.text.contains(';') {
            self.text_error = translate(cx, "visual-tools-a-drawing-can-t-contain").to_string();
        } else {
            self.text_error = translate(cx, "visual-tools-a-shape-needs-a-drawing").to_string();
        }
        cx.notify();
    }

    fn text_left(&mut self, cx: &mut Context<Self>) {
        self.edition.end_typing();
        if !self.text_error.is_empty() {
            self.show_fields(cx);
        }
    }

    fn select_row(&mut self, index: i32, cx: &mut Context<Self>) {
        let count = self.edition.presets().len() as i32;
        if index < 0 || index >= count || index == self.edition.selection() {
            return;
        }
        self.edition.select(index);
        self.show_fields(cx);
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = active_line_text(self.shell, cx);
        self.edition.add_shape(&line, Tier::Mine);
        self.kept(cx);
        self.show_fields(cx);
        window.focus(&self.name_focus, cx);
        self.name.select_all();
    }

    fn duplicate(&mut self, cx: &mut Context<Self>) {
        self.edition.duplicate();
        self.kept(cx);
        self.show_fields(cx);
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if self.edition.remove() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn take_from_line(&mut self, cx: &mut Context<Self>) {
        let line = active_line_text(self.shell, cx);
        if self.edition.take_from_line(&line) {
            self.kept(cx);
            self.show_fields(cx);
        } else {
            self.text_error = translate(cx, "visual-tools-the-active-line-has-no").to_string();
            cx.notify();
        }
    }

    fn set_mode(&mut self, mode: i32, cx: &mut Context<Self>) {
        if mode == self.edition.current().mode {
            return;
        }
        self.edition.set_mode(mode);
        self.kept(cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.edition.undo() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.edition.redo() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn undo_all(&mut self, cx: &mut Context<Self>) {
        if self.edition.undo_all() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn own_count(&self) -> usize {
        let defaults = default_names();
        self.edition
            .presets()
            .iter()
            .filter(|p| !defaults.contains(&p.name))
            .count()
    }

    fn answer(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.take() else {
            return;
        };
        match (ask, accept) {
            (Ask::Replace(name), true) => {
                self.edition.replace_named(&name);
                self.kept(cx);
                self.show_fields(cx);
            }
            (Ask::Replace(_), false) => {
                window.focus(&self.name_focus, cx);
                self.name.select_all();
            }
            (Ask::Restore, true) => {
                self.edition.restore_defaults(default_shape_presets());
                self.kept(cx);
                self.show_fields(cx);
            }
            (Ask::Restore, false) => {}
        }
        cx.notify();
    }

    fn cycle_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = [
            self.list_focus.clone(),
            self.name_focus.clone(),
            self.text_focus.clone(),
        ];
        let at = order.iter().position(|f| f.is_focused(window)).unwrap_or(0);
        let next = if back { (at + 2) % 3 } else { (at + 1) % 3 };
        window.focus(&order[next], cx);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        if self.ask.is_some() {
            if matches!(ks.key.as_str(), "escape" | "enter") {
                self.answer(false, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.more_at.is_some() {
            if ks.key == "escape" {
                self.more_at = None;
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if ctrl && ks.key == "z" && !ks.modifiers.shift {
            self.undo(cx);
            cx.stop_propagation();
            return;
        }
        if ctrl && (ks.key == "y" || (ks.key == "z" && ks.modifiers.shift)) {
            self.redo(cx);
            cx.stop_propagation();
            return;
        }
        match ks.key.as_str() {
            "escape" if self.is_column() => {
                self.close_editor(window, cx);
                cx.stop_propagation();
                return;
            }
            "escape" => return,
            "tab" => {
                self.cycle_focus(ks.modifiers.shift, window, cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
        if self.name_focus.is_focused(window) {
            if ks.key == "enter" {
                self.name_left(cx);
            } else {
                let before = self.name.text.clone();
                let limit = ShapesEdition::NAME_MAX_LENGTH.max(before.chars().count());
                match self.name.key(ks, false, cx) {
                    FieldKey::Edited if self.name.text.chars().count() > limit => {
                        let caret = self.name.caret.min(before.len());
                        self.name.text = before;
                        self.name.caret = caret;
                    }
                    FieldKey::Edited => self.name_typed(cx),
                    FieldKey::Moved => {}
                    FieldKey::Ignored => return,
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.text_focus.is_focused(window) {
            match self.text.key(ks, true, cx) {
                FieldKey::Edited => self.text_typed(cx),
                FieldKey::Moved => {}
                FieldKey::Ignored => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let sel = self.edition.selection();
        match ks.key.as_str() {
            "up" => self.select_row(sel - 1, cx),
            "down" => self.select_row(sel + 1, cx),
            "enter" if self.is_column() => self.close_editor(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn heading(text: SharedString) -> Div {
    div().font_weight(gpui::FontWeight::SEMIBOLD).child(text)
}

fn rule(p: &Palette) -> Div {
    div().h(px(1.0)).w_full().bg(p.line).mt(px(6.0))
}

fn field_error(text: &str, p: &Palette, window: &Window, cx: &App) -> Option<AnyElement> {
    if text.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_row()
            .gap(px(6.0))
            .children(
                icon("notice-error", 14.0, p.roles.danger(), window, cx)
                    .map(|i| div().mt(px(1.0)).child(i)),
            )
            .child(
                div()
                    .flex_1()
                    .text_color(p.danger)
                    .child(SharedString::from(text.to_owned())),
            )
            .into_any_element(),
    )
}

fn icon_text_button(
    id: &'static str,
    role: &str,
    text: SharedString,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    let tint = if enabled {
        p.roles.text()
    } else {
        p.roles.disabled()
    };
    let hover = p.hover;
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(28.0))
        .px(px(12.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if enabled { p.control } else { p.line })
        .bg(p.raised)
        .text_color(if enabled { p.text } else { p.disabled })
        .when(enabled, move |d| d.hover(move |s| s.bg(hover)))
        .a11y_button(text.clone())
        .children(icon(role, 16.0, tint, window, cx))
        .child(text)
}

impl ShapesWindow {
    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let defaults = default_names();
        let selection = self.edition.selection();
        let mut rows = div()
            .id("shape-list")
            .track_focus(&self.list_focus)
            .a11y_static_text(translate(cx, "visual-tools-shapes"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let yours = translate(cx, "visual-tools-yours-10a84507");
        for (i, preset) in self.edition.presets().iter().enumerate() {
            let selected = i as i32 == selection;
            let own = !defaults.contains(&preset.name);
            let raised = p.raised;
            let mut row = div()
                .id(("shape-row", i))
                .relative()
                .h(px(ROW_HEIGHT))
                .flex_shrink_0()
                .pl(px(6.0))
                .pr(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .a11y_button(SharedString::from(preset.name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.select_row(i as i32, cx)));
            if selected {
                row = row.bg(p.select).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(3.0))
                        .h_full()
                        .bg(p.accent),
                );
            } else {
                row = row.hover(move |s| s.bg(raised));
            }
            row = row
                .child(thumbnail(Rc::new(outline(&preset.shape)), &p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(if preset.mark.hidden { p.muted } else { p.text })
                        .when(selected, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                        .child(SharedString::from(preset.name.clone())),
                );
            if own {
                row = row.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child(yours.clone()),
                );
            }
            rows = rows.child(row);
        }

        let can_remove = self.edition.can_remove();
        let delete_tip = if can_remove {
            translate(cx, "visual-tools-delete")
        } else {
            translate(cx, "visual-tools-the-list-keeps-at-least-193c045a")
        };
        let more_cell = self.more_cell.clone();
        let footer = div()
            .m(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(
                tool_button("shapes-add", "add", 24.0, false, true, window, cx)
                    .tooltip(tip_builder(translate(cx, "visual-tools-new-shape")))
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            )
            .child(
                tool_button(
                    "shapes-duplicate",
                    "duplicate",
                    24.0,
                    false,
                    true,
                    window,
                    cx,
                )
                .tooltip(tip_builder(translate(cx, "visual-tools-duplicate")))
                .on_click(cx.listener(|this, _, _, cx| this.duplicate(cx))),
            )
            .child({
                let b = tool_button(
                    "shapes-delete",
                    "delete",
                    24.0,
                    false,
                    can_remove,
                    window,
                    cx,
                )
                .tooltip(tip_builder(delete_tip));
                if can_remove {
                    b.on_click(cx.listener(|this, _, _, cx| this.remove(cx)))
                } else {
                    b
                }
            })
            .child(div().flex_1())
            .child(
                tool_button(
                    "shapes-more",
                    "panel-menu",
                    24.0,
                    self.more_at.is_some(),
                    true,
                    window,
                    cx,
                )
                .relative()
                .child(bounds_probe(self.more_cell.clone(), None))
                .tooltip(tip_builder(translate(cx, "visual-tools-more-options")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.more_at = if this.more_at.is_some() {
                        None
                    } else {
                        Some(below(more_cell.get()))
                    };
                    cx.notify();
                })),
            );

        let box_el = if self.is_column() {
            div().w_full().h(px(200.0))
        } else {
            div().w(px(LIST_WIDTH)).min_h(px(LIST_HEIGHT)).h_full()
        };
        box_el
            .flex_shrink_0()
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(rows)
            .child(div().h(px(1.0)).bg(p.line))
            .child(footer)
    }

    fn render_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let read_only = self.edition.read_only();
        let name_focused = self.name_focus.is_focused(window);
        let text_focused = self.text_focus.is_focused(window);
        let focus_colour = colour_to_rgba(p.roles.focus());
        let field_border = |focused: bool, error: bool| {
            if error {
                (p.danger, true)
            } else if focused {
                (focus_colour, true)
            } else {
                (p.line, false)
            }
        };

        let (name_border, name_thick) =
            match field_border(name_focused, !self.name_error.is_empty()) {
                (_, false) => (p.control, false),
                thick => thick,
            };
        let column_mode = self.is_column();
        let name_field = div()
            .id("shape-name")
            .track_focus(&self.name_focus)
            .a11y_text_field(
                translate(cx, "visual-tools-name"),
                SharedString::from(self.name.text.clone()),
                false,
            )
            .when(column_mode, |d| d.w_full())
            .when(!column_mode, |d| d.w(px(220.0)))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .px(px(6.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(p.field)
            .when(name_thick, |d| d.border_2())
            .when(!name_thick, |d| d.border_1())
            .border_color(name_border)
            .cursor_text()
            .child(self.name.styled(name_focused, &p));

        let mode = self.edition.current().mode;
        let labels = [
            translate(cx, "visual-tools-width-and-height"),
            translate(cx, "visual-tools-keep-aspect-ratio"),
            translate(cx, "visual-tools-width-only"),
        ];
        let enabled = !read_only;
        let mut segments = div()
            .when(column_mode, |d| {
                d.min_h(px(ThemeMetrics::CONTROL_HEIGHT)).items_stretch()
            })
            .when(!column_mode, |d| d.h(px(ThemeMetrics::CONTROL_HEIGHT)))
            .w_full()
            .flex()
            .flex_row()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if enabled { p.control } else { p.line });
        let corner = px(ThemeMetrics::RADIUS - 1.0);
        let last = labels.len() - 1;
        for (i, label) in labels.into_iter().enumerate() {
            let checked = i as i32 == mode;
            let mut hover = p.raised;
            hover.a *= 0.6;
            let mut cell = div()
                .id(("shape-mode", i))
                .relative()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(if enabled { p.text } else { p.disabled })
                .a11y_checkbox(label.clone(), checked)
                .when(column_mode, |d| {
                    d.min_w_0().px(px(6.0)).py(px(3.0)).text_center().child(
                        div()
                            .w_full()
                            .text_center()
                            .line_clamp(2)
                            .child(label.clone()),
                    )
                })
                .when(!column_mode, |d| {
                    d.h_full()
                        .px(px(10.0))
                        .whitespace_nowrap()
                        .child(label.clone())
                })
                .when(i == 0, |d| d.rounded_tl(corner).rounded_bl(corner))
                .when(i == last, |d| d.rounded_tr(corner).rounded_br(corner))
                .when(checked, |d| {
                    d.bg(p.select).font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .when(!checked && enabled, move |d| d.hover(move |s| s.bg(hover)));
            if i > 0 {
                cell = cell.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(1.0))
                        .h_full()
                        .bg(if enabled { p.control } else { p.line }),
                );
            }
            if checked {
                cell = cell.child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .w_full()
                        .h(px(2.0))
                        .bg(p.accent),
                );
            }
            if enabled {
                cell =
                    cell.on_click(cx.listener(move |this, _, _, cx| this.set_mode(i as i32, cx)));
            }
            segments = segments.child(cell);
        }

        let (text_border, text_thick) = field_border(text_focused, !self.text_error.is_empty());
        let text_area = div()
            .id("shape-text")
            .track_focus(&self.text_focus)
            .a11y_text_field(
                translate(cx, "visual-tools-drawing"),
                SharedString::from(self.text.text.clone()),
                true,
            )
            .when(column_mode, |d| d.w_full().h(px(90.0)).flex_shrink_0())
            .when(!column_mode, |d| d.flex_1().min_h(px(90.0)))
            .p(px(6.0))
            .overflow_y_scroll()
            .bg(p.field)
            .when(text_thick, |d| d.border_2())
            .when(!text_thick, |d| d.border_1())
            .border_color(text_border)
            .font_family("monospace")
            .cursor_text()
            .child(self.text.styled(text_focused, &p));

        let take = icon_text_button(
            "shape-from-line",
            "tool-drawing",
            translate(cx, "visual-tools-take-from-the-active-line"),
            enabled,
            window,
            cx,
        )
        .tooltip(tip_builder(translate(
            cx,
            "visual-tools-put-the-active-line-s",
        )));
        let take = if enabled {
            take.on_click(cx.listener(|this, _, _, cx| this.take_from_line(cx)))
        } else {
            take
        };

        let mut column = if column_mode {
            div().w_full().flex().flex_col().gap(px(8.0))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .mx(px(20.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
        };
        if read_only {
            column = column.child(div().text_color(p.muted).child(translate(
                cx,
                "visual-tools-hidden-by-the-project-s-f9cf3edb",
            )));
        }
        column
            .child(heading(translate(cx, "visual-tools-name")))
            .child(name_field)
            .children(field_error(&self.name_error, &p, window, cx))
            .child(rule(&p))
            .child(heading(translate(cx, "visual-tools-scale-from-the-cursor")).mt(px(6.0)))
            .child(segments)
            .child(rule(&p))
            .child(heading(translate(cx, "visual-tools-drawing")).mt(px(6.0)))
            .child(text_area)
            .children(field_error(&self.text_error, &p, window, cx))
            .child(div().flex().child(take))
    }

    fn render_preview(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let column_mode = self.is_column();
        let side = if column_mode {
            crate::fullscreen_typesetting::inspector_width(window) - 24.0
        } else {
            PREVIEW_WIDTH
        };
        let shape = outline(&self.edition.current().shape);
        let (_, _, bw, bh) = shape.rect();
        let show = self.text_error.is_empty();
        let caption = if !show {
            translate(cx, "visual-tools-the-shape-keeps-its-last").to_string()
        } else if bw > 0.0 || bh > 0.0 {
            format_size(cx, bw, bh)
        } else {
            String::new()
        };
        let shape = Rc::new(shape);
        let frame = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                window.paint_quad(gpui::fill(bounds, Hsla::from(p.field)));
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    paint_preview(&shape, show, &p, bounds, window);
                });
                window.paint_quad(gpui::outline(bounds, p.line, gpui::BorderStyle::Solid));
            },
        )
        .when(column_mode, |d| d.w_full().h(px(side)))
        .when(!column_mode, |d| {
            d.w(px(PREVIEW_WIDTH)).h(px(PREVIEW_WIDTH))
        });
        let wrap = if column_mode {
            div().w_full()
        } else {
            div().w(px(PREVIEW_WIDTH)).flex_shrink_0()
        };
        wrap.flex()
            .flex_col()
            .gap(px(8.0))
            .child(heading(translate(cx, "visual-tools-preview")))
            .child(frame)
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .text_center()
                    .text_color(p.muted)
                    .child(SharedString::from(caption)),
            )
    }

    fn render_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.ask.as_ref()?;
        let p = Palette::of(cx);
        let title = translate(cx, "visual-tools-edit-shapes-ecc46347");
        let (text, detail, accept, reject) = match ask {
            Ask::Replace(_) => (
                format_arg(cx, "visual-tools-replace-the-shape", &self.taken),
                format_arg(
                    cx,
                    "visual-tools-takes-its-name-and-its",
                    &self.edition.current().name,
                ),
                translate(cx, "visual-tools-replace"),
                translate(cx, "visual-tools-keep-editing"),
            ),
            Ask::Restore => {
                let own = self.own_count();
                let first = if own > 0 {
                    translate_count(cx, "visual-tools-your-shape-s-are-removed", own)
                } else {
                    translate(cx, "visual-tools-the-five-default-shapes-come").to_string()
                };
                (
                    translate(cx, "visual-tools-restore-the-default-shapes").to_string(),
                    format!(
                        "{first} {}",
                        translate(cx, "visual-tools-undo-brings-yours-back-while")
                    ),
                    translate(cx, "visual-tools-restore-defaults"),
                    translate(cx, "visual-tools-cancel"),
                )
            }
        };
        let danger_on = p.on_accent;
        let accept_button = div()
            .id("shapes-ask-accept")
            .h(px(28.0))
            .min_w(px(80.0))
            .px(px(14.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(p.danger)
            .bg(p.danger)
            .text_color(danger_on)
            .a11y_button(accept.clone())
            .child(accept)
            .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)));
        let reject_button = push_button("shapes-ask-reject", reject, true, true, &p)
            .on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)));
        let card = div()
            .id("shapes-ask")
            .occlude()
            .a11y_dialog(title, true, true)
            .w(px(440.0))
            .p(px(24.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(p.panel)
            .border_1()
            .border_color(p.line)
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(16.0))
                    .children(icon("notice-warning", 32.0, p.roles.warning(), window, cx))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(SharedString::from(text)),
                            )
                            .child(div().text_color(p.muted).child(SharedString::from(detail))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(accept_button)
                    .child(reject_button),
            );
        let mut shade = p.panel;
        shade.a = 0.5;
        if self.is_column() {
            let viewport = window.viewport_size();
            return Some(
                gpui::deferred(
                    gpui::anchored()
                        .position_mode(gpui::AnchoredPositionMode::Window)
                        .position(point(px(0.0), px(0.0)))
                        .child(
                            div()
                                .id("shapes-ask-backdrop")
                                .occlude()
                                .w(viewport.width)
                                .h(viewport.height)
                                .bg(shade)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(card),
                        ),
                )
                .with_priority(3)
                .into_any_element(),
            );
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(shade)
                .flex()
                .items_center()
                .justify_center()
                .child(card)
                .into_any_element(),
        )
    }
    fn undo_redo_buttons(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_undo = self.edition.can_undo();
        let can_redo = self.edition.can_redo();
        let mut undo = icon_text_button(
            "shapes-undo",
            "undo",
            translate(cx, "visual-tools-undo-cab41851"),
            can_undo,
            window,
            cx,
        );
        if can_undo {
            let tip = format_arg(
                cx,
                "visual-tools-undo-b8788a30",
                &step_text(self.edition.undo_step(), cx),
            );
            undo = undo
                .tooltip(tip_builder(tip))
                .on_click(cx.listener(|this, _, _, cx| this.undo(cx)));
        }
        let mut redo = icon_text_button(
            "shapes-redo",
            "redo",
            translate(cx, "visual-tools-redo-f18ba330"),
            can_redo,
            window,
            cx,
        );
        if can_redo {
            let tip = format_arg(
                cx,
                "visual-tools-redo-35cf688a",
                &step_text(self.edition.redo_step(), cx),
            );
            redo = redo
                .tooltip(tip_builder(tip))
                .on_click(cx.listener(|this, _, _, cx| this.redo(cx)));
        }
        vec![undo.into_any_element(), redo.into_any_element()]
    }
}

impl Render for ShapesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_blur_subs(window, cx);
        let column_mode = self.is_column();
        let list = self.render_list(window, cx);
        let fields = self.render_fields(window, cx);
        let preview = self.render_preview(window, cx);

        let content = if column_mode {
            let foot = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .children(self.undo_redo_buttons(window, cx));
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(list)
                .child(fields)
                .child(preview)
                .child(foot)
        } else {
            div()
                .w_full()
                .flex_grow_1()
                .min_h(px(LIST_HEIGHT))
                .flex()
                .flex_row()
                .child(list)
                .child(fields)
                .child(preview)
        };

        let mut root = div()
            .id("shapes-edition")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .w_full()
            .when(!column_mode, |d| {
                d.flex_grow_1().min_h_0().flex().flex_col()
            })
            .child(content);

        if let Some(at) = self.more_at {
            let mut restore = MenuEntry::new(translate(
                cx,
                "visual-tools-restore-default-shapes-e0f0ed90",
            ));
            restore.icon = Some("restore-default".into());
            let mut undo_all = MenuEntry::new(translate(cx, "visual-tools-undo-all-changes"));
            undo_all.icon = Some("undo".into());
            undo_all.separator_before = true;
            let this = cx.entity().downgrade();
            let close = this.clone();
            root = root.child(popup_menu(
                "shapes-more-menu",
                at,
                vec![restore, undo_all],
                Rc::new(move |ix, _, cx| {
                    let _ = this.update(cx, |w, cx| {
                        if ix == 0 {
                            w.ask = Some(Ask::Restore);
                            cx.notify();
                        } else {
                            w.undo_all(cx);
                        }
                    });
                }),
                None,
                Rc::new(move |_, cx| {
                    let _ = close.update(cx, |w, cx| {
                        w.more_at = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }
        root.children(self.render_ask(window, cx))
    }
}

impl DialogContent for ShapesWindow {
    fn leading_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.undo_redo_buttons(window, cx)
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let close = push_button(
            "shapes-close",
            translate(cx, "visual-tools-close"),
            true,
            true,
            &p,
        )
        .track_focus(&self.close_focus)
        .on_click(cx.listener(|this, _, window, cx| this.close_editor(window, cx)));
        vec![close.into_any_element()]
    }
}
