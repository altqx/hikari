use std::rc::Rc;

use gpui::accesskit;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FillOptions, FillRule,
    FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent, LineJoin, MouseButton, MouseDownEvent,
    PathBuilder, PathStyle, Pixels, Point, Render, Rgba, ScrollHandle, SharedString, StrokeOptions,
    Subscription, Window, canvas, div, point, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ControlColours, FieldInput, Segment, SegmentedButtons, TextField, TierChip,
    TierTransfer, ToolButton, body_text, padded_text_area, rgba,
};
use hikari_shell::{
    CommandRegistry, DialogButtonRole, DialogContent, DialogSpec, DialogWindowSpec, I18nHandle,
    LocaleDirectionExt as _, Modality, TextMenu, colour_to_rgba, open_dialog_window,
};
use hikari_theme::{TypeRole, UiFont};
use hikari_visual_tools::{
    ClashChoice, ShapeNameCheck, ShapePreset, ShapesEdition, Tier, default_shape_presets,
    script::line_text,
};

use crate::dialog_kit::{DialogHandle, InputsHome, ask, history_buttons, question_button};
use crate::host::editable_session_entity;
use crate::tiered_editor::{
    EditorWords, TieredEditor, is_menu_key, more_button, new_item_button, open_tier_menu,
    settings_tier,
};
use crate::views::{translate, translate_count};
use crate::widgets::{BoundsCell, MenuButton, Palette, icon};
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

pub(crate) fn new_inspector_shapes(shell: WindowId, cx: &mut App) -> Entity<ShapesWindow> {
    let edition = current_edition(shell, cx);
    cx.new(|cx| ShapesWindow::new_with_host(shell, edition, Host::Inspector, Rc::default(), cx))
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
    let mut spec = DialogWindowSpec::titled("shapesEdition", TITLE);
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

const TITLE: &str = "visual-tools-edit-shapes-ecc46347";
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
    let document = session.document();
    document
        .line(active)
        .map(|line| line_text(Some(document), line))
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Window,
    Inspector,
}

#[derive(Clone)]
struct Inputs {
    name: Entity<InputState>,
    text: Entity<TextareaState>,
}

/// qt-final `ShapesEditionDialog`: the Drawing tool's shape presets, edited live with undo.
pub struct ShapesWindow {
    shell: WindowId,
    host: Host,
    handle: DialogHandle,
    list_focus: FocusHandle,
    close_focus: FocusHandle,
    edition: ShapesEdition,
    published: u64,
    home: InputsHome,
    inputs: Option<Inputs>,
    fields_stale: bool,
    name_error: String,
    taken: String,
    text_error: String,
    list_scroll: ScrollHandle,
    more_menu: MenuButton,
    more_cell: BoundsCell,
    asking: bool,
    _subs: Vec<Subscription>,
}

impl Focusable for ShapesWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl TieredEditor for ShapesWindow {
    type Item = ShapePreset;
    const WORDS: EditorWords = EditorWords {
        clash_dialog: "shapeClashes",
        save_list: "shapes",
        copy_title: "visual-tools-copy-shape",
        move_title: "visual-tools-move-shape",
        project_has_it: "visual-tools-the-project-already-has-a-411b24b9",
        you_have_it: "visual-tools-you-already-have-a-shape",
        restore: "visual-tools-restore-default-shapes-e0f0ed90",
    };

    fn items(&self) -> &[ShapePreset] {
        self.edition.presets()
    }

    fn selection(&self) -> i32 {
        self.edition.selection()
    }

    fn more_menu(&mut self) -> &mut MenuButton {
        &mut self.more_menu
    }

    fn name_settled(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.name_error.is_empty() {
            let name = self.inputs(window, cx).name.read(cx).value().to_string();
            self.name_left(name, window, cx);
        }
        !self.asking
    }

    fn add_to(&mut self, tier: Tier, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        let line = active_line_text(self.shell, cx);
        self.edition.add_shape(&line, tier);
        self.kept(cx);
        self.show_fields(cx);
        self.edit_name(window, cx);
    }

    fn send(&mut self, transfer: TierTransfer, clash: &ClashChoice, cx: &mut Context<Self>) {
        let moves = transfer == TierTransfer::Move;
        self.edition
            .send_to_other_tier(moves, clash, &clash.new_name);
        self.kept(cx);
        self.show_fields(cx);
    }

    fn ask_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.own_count();
        let first = if own > 0 {
            translate_count(cx, "visual-tools-your-shape-s-are-removed", own)
        } else {
            translate(cx, "visual-tools-the-five-default-shapes-come").to_string()
        };
        let undo = translate(cx, "visual-tools-undo-brings-yours-back-while");
        let spec = DialogSpec::new("shapesRestore", TITLE)
            .message(translate(cx, "visual-tools-restore-the-default-shapes"))
            .detail(format!("{first} {undo}"))
            .buttons(vec![
                question_button(
                    "restore",
                    "visual-tools-restore-defaults",
                    DialogButtonRole::Danger,
                ),
                question_button("cancel", "visual-tools-cancel", DialogButtonRole::Cancel),
            ]);
        ask(spec, window, cx, |this, accepted, _, cx| {
            if accepted {
                this.edition.restore_defaults(default_shape_presets());
                this.kept(cx);
                this.show_fields(cx);
            }
        });
    }

    fn undo_all(&mut self, cx: &mut Context<Self>) {
        if self.edition.undo_all() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }
}

impl ShapesWindow {
    fn new(
        shell: WindowId,
        edition: ShapesEdition,
        handle: DialogHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_host(shell, edition, Host::Window, handle, cx)
    }

    fn new_with_host(
        shell: WindowId,
        edition: ShapesEdition,
        host: Host,
        handle: DialogHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let published = edition.revision();
        let list_scroll = ScrollHandle::new();
        list_scroll.scroll_to_item(usize::try_from(edition.selection()).unwrap_or(0));
        Self {
            shell,
            host,
            handle,
            list_focus: cx.focus_handle().tab_stop(true),
            close_focus: cx.focus_handle().tab_stop(true),
            edition,
            published,
            home: InputsHome::default(),
            inputs: None,
            fields_stale: true,
            name_error: String::new(),
            taken: String::new(),
            text_error: String::new(),
            list_scroll,
            more_menu: MenuButton::default(),
            more_cell: BoundsCell::default(),
            asking: false,
            _subs: Vec::new(),
        }
    }

    fn inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Inputs {
        if self.home.moves_to(window) {
            self.inputs = None;
            self.fields_stale = true;
        }
        if let Some(inputs) = &self.inputs {
            return inputs.clone();
        }
        let name = cx.new(|cx| InputState::new(window, cx));
        let text = cx.new(|cx| TextareaState::new(window, cx));
        self._subs = vec![
            cx.subscribe_in(
                &name,
                window,
                |this, name, event: &InputEvent, window, cx| {
                    let typed = name.read(cx).value().to_string();
                    match event {
                        InputEvent::Change => this.name_typed(&typed, cx),
                        InputEvent::Blur | InputEvent::PressEnter { .. } => {
                            this.name_left(typed, window, cx);
                        }
                        InputEvent::Focus => {}
                    }
                },
            ),
            cx.subscribe_in(
                &text,
                window,
                |this, text, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let typed = text.read(cx).value();
                        this.text_typed(&typed, cx);
                    }
                    InputEvent::Blur => this.text_left(cx),
                    InputEvent::Focus | InputEvent::PressEnter { .. } => {}
                },
            ),
        ];
        self.inputs.insert(Inputs { name, text }).clone()
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Inputs {
        let inputs = self.inputs(window, cx);
        if std::mem::take(&mut self.fields_stale) {
            let current = self.edition.current().clone();
            if *inputs.name.read(cx).value() != *current.name {
                inputs
                    .name
                    .update(cx, |input, cx| input.set_value(current.name, window, cx));
            }
            if *inputs.text.read(cx).value() != *current.shape {
                inputs
                    .text
                    .update(cx, |input, cx| input.set_value(current.shape, window, cx));
            }
        }
        inputs
    }

    fn edit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.sync_inputs(window, cx).name;
        name.update(cx, |name, cx| {
            name.focus(window, cx);
            name.select_all(window, cx);
        });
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
        self.name_error.clear();
        self.text_error.clear();
        self.fields_stale = true;
        if let Some(row) = self.selected_row() {
            self.list_scroll.scroll_to_item(row);
        }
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

    fn set_name(&mut self, name: &str, cx: &mut Context<Self>) -> ShapeNameCheck {
        if name == self.edition.current().name {
            return ShapeNameCheck::Ok;
        }
        let mut taken = String::new();
        let check = self.edition.set_name(name, Some(&mut taken));
        self.taken = taken;
        if check == ShapeNameCheck::Ok {
            self.kept(cx);
        }
        check
    }

    fn name_typed(&mut self, name: &str, cx: &mut Context<Self>) {
        self.name_error = match self.set_name(name, cx) {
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

    fn name_left(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking || self.name_error.is_empty() {
            self.edition.end_typing();
            return;
        }
        if self.set_name(&name, cx) != ShapeNameCheck::Taken {
            self.show_fields(cx);
            return;
        }
        let current = self.edition.current().name.clone();
        let spec = DialogSpec::new("shapesReplace", TITLE)
            .message(format_arg(
                cx,
                "visual-tools-replace-the-shape",
                &self.taken,
            ))
            .detail(format_arg(
                cx,
                "visual-tools-takes-its-name-and-its",
                &current,
            ))
            .buttons(vec![
                question_button("replace", "visual-tools-replace", DialogButtonRole::Danger),
                question_button(
                    "keep",
                    "visual-tools-keep-editing",
                    DialogButtonRole::Cancel,
                ),
            ]);
        self.asking = ask(spec, window, cx, move |this, accepted, window, cx| {
            this.asking = false;
            if accepted {
                this.edition.replace_named(&name);
                this.kept(cx);
                this.show_fields(cx);
            } else {
                this.edit_name(window, cx);
            }
        });
    }

    fn text_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        if text == self.edition.current().shape {
            return;
        }
        if self.edition.set_shape(text) {
            self.text_error.clear();
            self.kept(cx);
        } else if text.contains(';') {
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

    fn duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        self.edition.duplicate();
        self.kept(cx);
        self.show_fields(cx);
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        if self.edition.remove() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn take_from_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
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

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        if self.edition.undo() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        if self.edition.redo() {
            self.kept(cx);
        }
        self.show_fields(cx);
    }

    fn has_project(&self, cx: &mut App) -> bool {
        visual_tools(self.shell, cx).read(cx).has_project_shapes()
    }

    fn selected_row(&self) -> Option<usize> {
        usize::try_from(self.edition.selection()).ok()
    }

    fn selected_row_corner(&self) -> Option<Point<Pixels>> {
        let row = self.list_scroll.bounds_for_item(self.selected_row()?)?;
        Some(row.bottom_left() + self.list_scroll.offset())
    }

    fn own_count(&self) -> usize {
        let defaults = default_names();
        self.edition
            .presets()
            .iter()
            .filter(|p| !defaults.contains(&p.name))
            .count()
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let inputs = self.inputs(window, cx);
        let typing = inputs.name.focus_handle(cx).is_focused(window)
            || inputs.text.focus_handle(cx).is_focused(window);
        let in_list = self.list_focus.is_focused(window);
        let selection = self.edition.selection();
        match ks.key.as_str() {
            "escape" if self.is_column() => self.close_editor(window, cx),
            "z" | "y" if ctrl && typing => {}
            "z" if ctrl && !ks.modifiers.shift => self.undo(window, cx),
            "z" | "y" if ctrl => self.redo(window, cx),
            "enter" if typing => {}
            "enter" if in_list && self.is_column() => self.close_editor(window, cx),
            "up" if in_list => self.select_row(selection - 1, cx),
            "down" if in_list => self.select_row(selection + 1, cx),
            _ if in_list && is_menu_key(ev) && self.has_project(cx) => {
                if let Some(at) = self.selected_row_corner() {
                    open_tier_menu(self, at, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn heading(text: SharedString) -> Div {
    div().font_weight(gpui::FontWeight::SEMIBOLD).child(text)
}

fn tier_heading(tier: Tier, p: &Palette, cx: &App) -> Div {
    let text = match tier {
        Tier::Project => "visual-tools-this-project",
        Tier::Mine => "visual-tools-yours-b3df9224",
    };
    heading(translate(cx, text))
        .flex()
        .flex_row_for(p.dir)
        .ps_for(p.dir, px(8.0))
        .pt(px(6.0))
        .pb(px(2.0))
        .text_color(p.muted)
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
            .flex_row_for(p.dir)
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

impl ShapesWindow {
    fn render_list(&mut self, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let defaults = default_names();
        let selection = self.edition.selection();
        let mut rows = div()
            .id("shape-list")
            .track_focus(&self.list_focus)
            .role(accesskit::Role::List)
            .aria_label(translate(cx, "visual-tools-shapes"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .flex()
            .flex_col();
        let has_project = self.has_project(cx);
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        let yours = translate(cx, "visual-tools-yours-10a84507");
        let mut tier_above = None;
        for (i, preset) in self.edition.presets().iter().enumerate() {
            let selected = i as i32 == selection;
            let own = !defaults.contains(&preset.name);
            let raised = p.raised;
            let mut row = div()
                .id(("shape-row", i))
                .relative()
                .h(px(ROW_HEIGHT))
                .flex_shrink_0()
                .ps_for(p.dir, px(6.0))
                .pe_for(p.dir, px(8.0))
                .flex()
                .flex_row_for(p.dir)
                .items_center()
                .gap(px(10.0))
                .role(accesskit::Role::ListItem)
                .aria_label(if preset.mark.hidden {
                    format_arg(
                        cx,
                        "visual-tools-hidden-by-the-project-s-d69aeb14",
                        &preset.name,
                    )
                } else {
                    preset.name.clone()
                })
                .aria_selected(selected)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.asking {
                        this.select_row(i as i32, cx);
                    }
                }))
                .when(has_project, |row| {
                    row.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            if !this.asking {
                                this.select_row(i as i32, cx);
                                open_tier_menu(this, ev.position, window, cx);
                            }
                        }),
                    )
                });
            if selected {
                row = row.bg(p.select).child(
                    div()
                        .absolute()
                        .end_for(p.dir.flipped(), px(0.0))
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
            let tier = preset.mark.tier;
            if has_project {
                row = row.children(i18n.as_ref().map(|i18n| {
                    TierChip::new(("shape-row-tier", i), i18n, settings_tier(tier))
                        .disabled(preset.mark.hidden)
                }));
            } else if own {
                row = row.child(
                    div()
                        .text_size(
                            UiFont::current(cx)
                                .role_size(TypeRole::pixel_factor(0.85, gpui::FontWeight::NORMAL)),
                        )
                        .text_color(p.muted)
                        .child(yours.clone()),
                );
            }
            let starts_tier = has_project && tier_above.replace(tier) != Some(tier);
            rows = rows.child(
                div()
                    .flex_shrink_0()
                    .when(starts_tier, |d| d.child(tier_heading(tier, &p, cx)))
                    .child(row),
            );
        }

        let can_remove = self.edition.can_remove();
        let delete_tip = if can_remove {
            translate(cx, "visual-tools-delete")
        } else {
            translate(cx, "visual-tools-the-list-keeps-at-least-193c045a")
        };
        let footer = div()
            .m(px(4.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(2.0))
            .children(new_item_button(
                "shapes-add",
                translate(cx, "visual-tools-new-shape"),
                has_project,
                cx,
            ))
            .child(
                ToolButton::new(
                    "shapes-duplicate",
                    "duplicate",
                    translate(cx, "visual-tools-duplicate"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.duplicate(window, cx))),
            )
            .child(
                ToolButton::new(
                    "shapes-delete",
                    "delete",
                    translate(cx, "visual-tools-delete"),
                )
                .tip(delete_tip)
                .disabled(!can_remove)
                .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx))),
            )
            .child(div().flex_1())
            .child(more_button(
                "shapes-more",
                self,
                &self.more_cell.clone(),
                has_project,
                cx,
            ));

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
        let inputs = self.sync_inputs(window, cx);
        let column_mode = self.is_column();
        let longest =
            ShapesEdition::NAME_MAX_LENGTH.max(inputs.name.read(cx).value().encode_utf16().count());
        let name_field = div().w_full().when(!column_mode, |d| d.w(px(220.0))).child(
            TextField::new("shape-name", &inputs.name)
                .aria_label(translate(cx, "visual-tools-name"))
                .aria_description(self.name_error.clone())
                .disabled(read_only)
                .filter(move |name| {
                    if name.encode_utf16().count() > longest {
                        FieldInput::Invalid
                    } else {
                        FieldInput::Acceptable
                    }
                }),
        );

        let modes = [
            "visual-tools-width-and-height",
            "visual-tools-keep-aspect-ratio",
            "visual-tools-width-only",
        ];
        let modes = modes.map(|id| Segment::new(translate(cx, id))).to_vec();
        let mode = usize::try_from(self.edition.current().mode).unwrap_or(0);
        let segments = SegmentedButtons::new("shape-mode", modes, mode)
            .aria_label(translate(cx, "visual-tools-scale-from-the-cursor"))
            .when(column_mode, SegmentedButtons::wraps_labels)
            .disabled(read_only)
            .on_activate(cx.processor(|this, mode: usize, _, cx| this.set_mode(mode as i32, cx)));

        let text_focused = inputs.text.focus_handle(cx).is_focused(window);
        let (text_border, text_width) = if !self.text_error.is_empty() {
            (p.danger, px(2.0))
        } else if text_focused {
            (colour_to_rgba(p.roles.focus()), px(2.0))
        } else {
            (p.line, px(1.0))
        };
        let colours = ControlColours::active(cx);
        let drawing = padded_text_area(Textarea::new(&inputs.text))
            .py(px(1.0))
            .appearance(false)
            .bordered(false)
            .disabled(read_only)
            .dims_disabled(false)
            .selection_colors(rgba(colours.accent), rgba(colours.on_accent))
            .text_size(body_text(cx))
            .text_color(if read_only { p.disabled } else { p.text })
            .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
            .aria_label(translate(cx, "visual-tools-drawing"))
            .aria_description(self.text_error.clone())
            .h_full();
        let text_menu = TextMenu::new(&inputs.text, window, cx);
        let text_frame = div()
            .absolute()
            .inset_0()
            .bg(p.field)
            .border(text_width)
            .border_color(text_border)
            .child(drawing);
        let text_area = div()
            .relative()
            .min_h(px(90.0))
            .when(column_mode, |d| d.w_full().h(px(90.0)).flex_shrink_0())
            .when(!column_mode, |d| d.flex_1())
            .child(text_menu.attach(text_frame, cx));

        let take = Button::new(
            "shape-from-line",
            translate(cx, "visual-tools-take-from-the-active-line"),
        )
        .icon("tool-drawing")
        .min_width(0.0)
        .tooltip(translate(cx, "visual-tools-put-the-active-line-s"))
        .disabled(read_only)
        .on_click(cx.listener(|this, _, window, cx| this.take_from_line(window, cx)));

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
            .child(div().flex().flex_row_for(p.dir).child(name_field))
            .children(field_error(&self.name_error, &p, window, cx))
            .child(rule(&p))
            .child(heading(translate(cx, "visual-tools-scale-from-the-cursor")).mt(px(6.0)))
            .child(segments)
            .child(rule(&p))
            .child(heading(translate(cx, "visual-tools-drawing")).mt(px(6.0)))
            .child(text_area)
            .children(field_error(&self.text_error, &p, window, cx))
            .child(div().flex().flex_row_for(p.dir).child(take))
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

    fn undo_redo_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let edition = &self.edition;
        let step = |allowed: bool, step: i32| allowed.then(|| step_text(step, cx));
        let undo = step(edition.can_undo(), edition.undo_step());
        let redo = step(edition.can_redo(), edition.redo_step());
        history_buttons("shapes", undo, redo, Self::undo, Self::redo, cx)
    }
}

impl Render for ShapesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let column_mode = self.is_column();
        let list = self.render_list(cx);
        let fields = self.render_fields(window, cx);
        let preview = self.render_preview(window, cx);

        let content = if column_mode {
            let foot = div()
                .flex()
                .flex_row_for(p.dir)
                .items_center()
                .gap(px(8.0))
                .children(self.undo_redo_buttons(cx));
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
                .flex_row_for(p.dir)
                .child(list)
                .child(fields)
                .child(preview)
        };

        div()
            .id("shapes-edition")
            .text_align_for(p.dir)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .w_full()
            .when(!column_mode, |d| {
                d.flex_grow_1().min_h_0().flex().flex_col()
            })
            .child(content)
    }
}

impl DialogContent for ShapesWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.undo_redo_buttons(cx)
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let close = Button::new("shapes-close", translate(cx, "visual-tools-close"))
            .primary()
            .track_focus(&self.close_focus)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.name_settled(window, cx) {
                    this.close_editor(window, cx);
                }
            }));
        vec![close.into_any_element()]
    }
}
