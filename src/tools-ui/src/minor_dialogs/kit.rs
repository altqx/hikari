use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId,
    Entity, FocusHandle, Focusable, FontWeight, Global, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, Render, SharedString, Styled as _, TitlebarOptions,
    Window, WindowBounds, WindowKind, WindowOptions, WindowVisibility, canvas, div, point, px,
    relative, size,
};
use gpui_component::Root;
use gpui_component::input::InputState;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, EditableComboBox, FieldError, Segment, SegmentedButtons, SpinBox,
    TextField,
};
use hikari_shell::{I18nHandle, active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge, Roles};

use crate::with_app_i18n;

pub(crate) const BODY_MARGIN: f32 = 24.0;
pub(crate) const BODY_SPACING: f32 = 12.0;
pub(crate) const FONT_PX: f32 = 13.0;
pub(crate) const SMALL_FONT_PX: f32 = 12.0;
const QT_LINE_HEIGHT: f32 = 1.38;
pub(crate) const DEMI_BOLD: FontWeight = FontWeight::SEMIBOLD;

pub(crate) fn mono_family(cx: &App) -> SharedString {
    let configured = cx
        .try_global::<hikari_shell::FontRegistry>()
        .and_then(|r| r.mono_family().map(|f| SharedString::from(f.to_owned())));
    configured.unwrap_or_else(|| {
        SharedString::new_static(if cfg!(windows) {
            "Consolas"
        } else if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "DejaVu Sans Mono"
        })
    })
}

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    with_app_i18n(cx, |i18n| SharedString::from(i18n.get(id).into_owned()))
}

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, hikari_i18n::FluentValue<'_>)]) -> String {
    let mut fluent = hikari_i18n::FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    with_app_i18n(cx, |i18n| i18n.format(id, &fluent))
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub panel: Hsla,
    pub raised: Hsla,
    pub field: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub control: Hsla,
    pub select: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub danger: Hsla,
    pub roles: Roles,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        let c = |v| Hsla::from(colour_to_rgba(v));
        Self {
            panel: c(roles.panel()),
            raised: c(roles.raised()),
            field: c(roles.field()),
            text: c(roles.text()),
            muted: c(roles.muted()),
            line: c(roles.line()),
            control: c(roles.control()),
            select: c(roles.select()),
            hover: c(roles.hover()),
            pressed: c(roles.pressed()),
            danger: c(roles.danger()),
            roles,
        }
    }
}

pub(crate) fn icon(
    role: &str,
    size_px: f32,
    tint: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let accent = active_theme(cx).roles.accent();
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size_px), tint, accent, false, window))
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size_px)).into_any_element())
}

pub(crate) trait DialogBody: Render + Focusable {
    fn title(&self, cx: &App) -> SharedString;
    fn natural_width(&self) -> f32;
    fn resizable(&self) -> bool {
        false
    }
    fn press_enter(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    fn closed(&mut self, _cx: &mut Context<Self>) {}
}

#[derive(Default)]
struct OpenDialogs(HashMap<&'static str, AnyWindowHandle>);

impl Global for OpenDialogs {}

pub(crate) fn is_open(id: &str, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(id))
        .is_some_and(|h| cx.windows().iter().any(|w| w.window_id() == h.window_id()))
}

pub(crate) fn raise_if_open(id: &'static str, cx: &mut App) -> bool {
    if !is_open(id, cx) {
        return false;
    }
    let handle = cx.global::<OpenDialogs>().0[id];
    let _ = handle.update(cx, |_, window, _| window.activate_window());
    true
}

pub(crate) fn close_dialog(id: &'static str, cx: &mut App) {
    let handle = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(id).copied());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) fn open_dialog<V: DialogBody + 'static>(
    id: &'static str,
    modal: bool,
    estimate: (f32, f32),
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    if raise_if_open(id, cx) {
        return;
    }
    let opener = cx
        .active_window()
        .and_then(|w| w.update(cx, |_, window, _| window.bounds()).ok());
    let estimate = size(px(estimate.0), px(estimate.1));
    let bounds = match opener {
        Some(o) => Bounds::new(
            point(
                o.origin.x + (o.size.width - estimate.width) / 2.0,
                o.origin.y + (o.size.height - estimate.height) / 2.0,
            ),
            estimate,
        ),
        None => Bounds::centered(None, estimate, cx),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::default()),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: if modal {
            WindowKind::Dialog
        } else {
            WindowKind::Floating
        },
        is_movable: true,
        is_resizable: true,
        is_minimizable: false,
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        let body = cx.new(|cx| build(window, cx));
        let title = body.read(cx).title(cx);
        window.set_window_title(&title);
        let focus = body.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        let host = cx.new(|cx| DialogWindowRoot::new(body, window, cx));
        cx.default_global::<OpenDialogs>()
            .0
            .insert(id, window.window_handle());
        cx.new(|cx| Root::new(host, window, cx))
    });
    opening.detach();
}

struct DialogWindowRoot<V: DialogBody> {
    body: Entity<V>,
    measured: Rc<Cell<Option<gpui::Size<Pixels>>>>,
    fitted: Option<gpui::Size<Pixels>>,
    _subscriptions: [gpui::Subscription; 2],
}

impl<V: DialogBody + 'static> DialogWindowRoot<V> {
    fn new(body: Entity<V>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let release = cx.on_release({
            let body = body.downgrade();
            move |_, cx| {
                let _ = body.update(cx, |b, cx| b.closed(cx));
            }
        });
        let shown = cx.observe_window_visibility(window, |this, visibility, window, cx| {
            if visibility == WindowVisibility::Visible {
                this.fit(window, cx);
            }
        });
        Self {
            body,
            measured: Rc::new(Cell::new(None)),
            fitted: None,
            _subscriptions: [release, shown],
        }
    }

    fn fit(&mut self, window: &mut Window, cx: &App) {
        let Some(natural) = self.measured.get() else {
            return;
        };
        let refits = !self.body.read(cx).resizable() || self.fitted.is_none();
        if refits && window.is_visible() && self.fitted != Some(natural) {
            self.fitted = Some(natural);
            if window.viewport_size() != natural {
                window.resize(natural);
            }
        }
    }
}

impl<V: DialogBody + 'static> Render for DialogWindowRoot<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let resizable = self.body.read(cx).resizable();
        let width = self.body.read(cx).natural_width();
        self.fit(window, cx);
        let measured = self.measured.clone();
        let fill = resizable && self.fitted.is_some();
        let body = self.body.clone();
        let rtl = cx
            .try_global::<I18nHandle>()
            .is_some_and(|h| h.0.read(cx).right_to_left());
        div()
            .id("hikari-dialog-window")
            .size_full()
            .flex()
            .items_start()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(FONT_PX))
            .line_height(relative(QT_LINE_HEIGHT))
            .when(rtl, |d| d.flex_row_reverse())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        window.remove_window();
                    }
                    "enter" => {
                        this.body.update(cx, |b, cx| b.press_enter(window, cx));
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .when(fill, |d| d.size_full())
                    .when(!fill, |d| d.flex_none())
                    .when(!fill && width > 0.0, |d| d.w(px(width)))
                    .child(body)
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let natural = gpui::Size {
                                    width: bounds.size.width.ceil(),
                                    height: bounds.size.height.ceil(),
                                };
                                if measured.get() != Some(natural) {
                                    measured.set(Some(natural));
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
    }
}

pub(crate) fn body_column() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(BODY_SPACING))
        .pt(px(BODY_MARGIN))
        .px(px(BODY_MARGIN))
}

pub(crate) fn footer(leading: Vec<AnyElement>, buttons: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .p(px(BODY_MARGIN))
        .children(leading)
        .child(div().flex_1())
        .child(div().flex().flex_row().gap(px(8.0)).children(buttons))
}

pub(crate) fn label(text: impl Into<SharedString>) -> Div {
    div().flex_none().child(text.into())
}

pub(crate) fn menu_heading(text: impl Into<SharedString>, inset: bool, cx: &App) -> Div {
    div()
        .when(inset, |d| d.px(px(12.0)))
        .pt(px(4.0))
        .pb(px(2.0))
        .text_size(px((FONT_PX * 0.85).round()))
        .font_weight(FontWeight::BOLD)
        .text_color(Palette::of(cx).muted)
        .child(text.into())
}

pub(crate) fn heading(text: impl Into<SharedString>) -> Div {
    div().font_weight(DEMI_BOLD).child(text.into())
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let button = Button::new(id, text).disabled(!enabled).on_click(on_click);
    if primary { button.primary() } else { button }
}

pub(crate) fn icon_flat_button(
    id: impl Into<ElementId>,
    role: &str,
    text: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, text)
        .flat()
        .icon(SharedString::from(role.to_owned()))
        .on_click(on_click)
}

pub(crate) fn flat_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, text).flat().on_click(on_click)
}

pub(crate) fn checkbox(
    id: impl Into<ElementId>,
    text: Option<SharedString>,
    checked: bool,
    enabled: bool,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> CheckBox {
    CheckBox::new(id, text.unwrap_or_default())
        .checked(checked)
        .disabled(!enabled)
        .on_toggle(move |on, window, cx| on_toggle(&on, window, cx))
}

pub(crate) fn radio(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    on_pick: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> CheckBox {
    CheckBox::radio(id, text)
        .checked(checked)
        .disabled(!enabled)
        .on_toggle(move |_, window, cx| on_pick(&(), window, cx))
}

pub(crate) fn segmented(
    id: &'static str,
    choices: Vec<SharedString>,
    current: usize,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> SegmentedButtons {
    SegmentedButtons::new(id, choices.into_iter().map(Segment::new).collect(), current)
        .on_activate(move |index, window, cx| on_pick(&index, window, cx))
}

fn sized(width: Option<f32>) -> Div {
    match width {
        Some(w) => div().w(px(w)).flex_none(),
        None => div().flex_1().min_w_0(),
    }
}

pub(crate) fn text_field(
    state: &Entity<InputState>,
    width: Option<f32>,
    monospace: bool,
    enabled: bool,
    cx: &App,
) -> Div {
    sized(width)
        .when(monospace, |d| d.font_family(mono_family(cx)))
        .child(TextField::new(("text-field", state.entity_id()), state).disabled(!enabled))
}

pub(crate) fn new_input(
    value: impl Into<SharedString>,
    placeholder: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value: SharedString = value.into();
    cx.new(|cx| {
        let state = InputState::new(window, cx).default_value(value);
        match placeholder {
            Some(p) => state.placeholder(p),
            None => state,
        }
    })
}

pub(crate) fn input_text(state: &Entity<InputState>, cx: &App) -> String {
    state.read(cx).value().to_string()
}

pub(crate) fn spin_box(spin: &Entity<SpinBox>, width: f32) -> Div {
    div().w(px(width)).flex_none().child(spin.clone())
}

pub(crate) fn editable_combo(
    id: &'static str,
    state: &Entity<InputState>,
    items: &[SharedString],
    width: f32,
) -> Div {
    sized(Some(width)).child(EditableComboBox::new(id, state, items.to_vec()))
}

pub(crate) fn combo(
    id: &'static str,
    items: &[SharedString],
    current: Option<usize>,
    width: Option<f32>,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    sized(width).child(
        ComboBox::new(id, items.to_vec(), current)
            .on_select(move |index, window, cx| on_pick(&index, window, cx)),
    )
}

pub(crate) fn list_frame(cx: &App) -> Div {
    let p = Palette::of(cx);
    div()
        .bg(p.field)
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
}

pub(crate) fn notice(text: impl Into<SharedString>, error: bool, window: &Window, cx: &App) -> Div {
    let p = Palette::of(cx);
    let tint = if error {
        p.roles.danger()
    } else {
        p.roles.warning()
    };
    div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .child(div().mt(px(2.0)).child(icon(
            if error {
                "notice-error"
            } else {
                "notice-warning"
            },
            14.0,
            tint,
            window,
            cx,
        )))
        .child(div().flex_1().child(text.into()))
}

pub(crate) fn field_error(text: impl Into<SharedString>) -> FieldError {
    FieldError::new("field-error", text)
}

impl<V: DialogBody + 'static> Focusable for DialogWindowRoot<V> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.body.read(cx).focus_handle(cx)
    }
}
