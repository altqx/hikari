use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, BoxShadow, Context, DispatchPhase, Div, ElementId, FocusHandle, Hsla, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels,
    Point, RenderOnce, ScrollDelta, ScrollEvent, SharedString, Stateful, Task, Window, accesskit,
    canvas, div, point, prelude::*, px, relative, size,
};
use hikari_theme::Colour;

use super::focus::{control_focus, tab_focused};
use super::style::{ControlColours, darker, focus_outline, lighter, over, rgba, with_opacity};
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};

pub type ValueHandler = Rc<dyn Fn(f64, &mut Window, &mut App)>;

const HANDLE: f32 = 14.0;
const HANDLE_PRESSED: f32 = 16.0;
const GROOVE: f32 = 4.0;
const VERTICAL_WIDTH: f32 = 20.0;

#[derive(Default)]
struct Drag {
    pressed: bool,
    bounds: Option<Bounds<Pixels>>,
}

pub(crate) fn window_drag_listeners(
    moved: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    released: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && event.dragging() {
                    moved(event.position, window, cx);
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    released(window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// The value at `x` along a horizontal slider of `bounds`, snapped to `step`.
pub fn slider_value_at(x: Pixels, bounds: Bounds<Pixels>, min: f64, max: f64, step: f64) -> f64 {
    let fraction = slider_fraction(x - bounds.origin.x, bounds.size.width);
    snap(min + fraction * (max - min), min, max, step)
}

fn slider_fraction(along: Pixels, length: Pixels) -> f64 {
    let travel = f32::from(length) - HANDLE;
    let along = f32::from(along) - HANDLE / 2.0;
    if travel > 0.0 {
        f64::from((along / travel).clamp(0.0, 1.0))
    } else {
        0.0
    }
}

fn snap(value: f64, min: f64, max: f64, step: f64) -> f64 {
    let stepped = if step > 0.0 {
        min + ((value - min) / step).round() * step
    } else {
        value
    };
    stepped.clamp(min.min(max), max.max(min))
}

fn key_step(min: f64, max: f64, step: f64) -> f64 {
    if step > 0.0 {
        step
    } else {
        (max - min) / 100.0
    }
}

/// Makes `face` a slider for screen readers, which can change it when there is a handler.
pub fn accessible_slider(
    face: Stateful<Div>,
    value: f64,
    (min, max): (f64, f64),
    step: f64,
    on_change: Option<ValueHandler>,
) -> Stateful<Div> {
    let key_step = key_step(min, max, step);
    let mut face = face
        .role(accesskit::Role::Slider)
        .aria_numeric_value(value)
        .aria_min_numeric_value(min)
        .aria_max_numeric_value(max)
        .aria_numeric_value_step(key_step);
    let Some(handler) = on_change else {
        return face;
    };
    for (action, delta) in [
        (accesskit::Action::Increment, key_step),
        (accesskit::Action::Decrement, -key_step),
    ] {
        let handler = Rc::clone(&handler);
        face = face.on_a11y_action(action, move |_, window, cx| {
            handler(snap(value + delta, min, max, step), window, cx);
        });
    }
    face.on_a11y_action(accesskit::Action::SetValue, move |data, window, cx| {
        if let Some(number) = requested_number(data) {
            handler(snap(number, min, max, step), window, cx);
        }
    })
}

/// The number a screen reader asks for with `SetValue`.
pub(super) fn requested_number(data: Option<&accesskit::ActionData>) -> Option<f64> {
    match data? {
        accesskit::ActionData::NumericValue(number) => Some(*number),
        accesskit::ActionData::Value(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SliderPalette {
    track_bg: Colour,
    track_border: Colour,
    fill_bg: Colour,
    thumb_bg: Colour,
    thumb_border: Colour,
    thumb_hover_bg: Colour,
    thumb_hover_border: Colour,
}

fn slider_palette(enabled: bool, c: &ControlColours) -> SliderPalette {
    let track_bg = if !enabled {
        if c.high_contrast {
            c.field
        } else {
            with_opacity(c.disabled, 0.28)
        }
    } else if c.high_contrast || c.dark {
        c.field
    } else {
        c.line
    };
    let track_border = if !enabled {
        if c.high_contrast {
            c.disabled
        } else {
            with_opacity(c.disabled, 0.45)
        }
    } else if c.high_contrast {
        c.line
    } else if c.dark {
        with_opacity(c.control, 0.45)
    } else {
        with_opacity(c.control, 0.35)
    };
    let fill_bg = if enabled {
        c.accent
    } else if c.high_contrast {
        c.disabled
    } else {
        with_opacity(c.disabled, 0.55)
    };
    let thumb_bg = if c.high_contrast || !c.dark {
        c.panel
    } else {
        c.raised
    };
    let thumb_border = if enabled { c.accent } else { c.disabled };
    let thumb_hover_border = if c.high_contrast {
        c.text
    } else if c.dark {
        lighter(c.accent, 1.1)
    } else {
        darker(c.accent, 1.15)
    };
    let thumb_hover_bg = over(c.hover, Some(thumb_bg));
    SliderPalette {
        track_bg,
        track_border,
        fill_bg,
        thumb_bg,
        thumb_border,
        thumb_hover_bg,
        thumb_hover_border,
    }
}

/// A rounded-pill track filled with accent up to a 14 px circular thumb that scales to 16 px
/// while pressed. The wheel only moves it when [`Slider::wheel`] is set.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    disabled: bool,
    wheel: bool,
    vertical: bool,
    focusable: bool,
    label: SharedString,
    focus: Option<FocusHandle>,
    on_change: Option<ValueHandler>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f64, min: f64, max: f64) -> Self {
        Self {
            id: id.into(),
            value,
            min,
            max,
            step: 0.0,
            disabled: false,
            wheel: false,
            vertical: false,
            focusable: true,
            label: SharedString::default(),
            focus: None,
            on_change: None,
        }
    }

    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    /// Stands the slider upright, `min` at the bottom; its flex row stretches it to full height.
    pub fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }

    /// Leaves the keyboard focus where it is, as Qt's `Qt.NoFocus`.
    pub fn no_focus(mut self) -> Self {
        self.focusable = false;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn wheel(mut self, enabled: bool) -> Self {
        self.wheel = enabled;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_change(mut self, handler: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let enabled = !self.disabled;
        let drag =
            window.use_keyed_state(ElementId::from((self.id.clone(), "drag")), cx, |_, _| {
                Drag::default()
            });
        let focus = (enabled && self.focusable)
            .then(|| control_focus(&self.id, self.focus.clone(), true, window, cx));
        let ring = focus.as_ref().is_some_and(|f| tab_focused(f, window, cx));
        let pressed = enabled && drag.read(cx).pressed;
        let span = self.max - self.min;
        let position = if span.abs() > f64::EPSILON {
            ((self.value - self.min) / span).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let mirrored = !self.vertical && program_direction(cx).is_rtl();
        let from_left = if mirrored { 1.0 - position } else { position };
        let handle = if pressed { HANDLE_PRESSED } else { HANDLE };
        let palette = slider_palette(enabled, &c);
        let (min, max, step, value) = (self.min, self.max, self.step, self.value);
        let key_step = key_step(min, max, step);

        let group: SharedString = format!("hikari-slider-{:?}", self.id).into();
        let vertical = self.vertical;
        let thickness = if vertical {
            VERTICAL_WIDTH
        } else {
            HANDLE_PRESSED
        };
        let across = |size: f32| px((thickness - size) / 2.0);
        let thumb_shadow = |pressed: bool| -> Vec<BoxShadow> {
            if c.high_contrast {
                return Vec::new();
            }
            let mut shadows = vec![BoxShadow {
                color: Hsla::from(rgba(with_opacity(
                    Colour::BLACK,
                    if c.dark { 0.36 } else { 0.16 },
                ))),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(if pressed { 4.0 } else { 2.5 }),
                spread_radius: px(0.0),
                inset: false,
            }];
            if pressed {
                shadows.push(BoxShadow {
                    color: Hsla::from(rgba(with_opacity(c.accent, 0.28))),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(2.0),
                    inset: false,
                });
            }
            shadows
        };
        let mut knob = div()
            .absolute()
            .map(|knob| {
                if vertical {
                    knob.left(across(handle))
                } else {
                    knob.top(across(handle))
                }
            })
            .size(px(handle))
            .rounded_full()
            .bg(rgba(if pressed {
                palette.thumb_hover_bg
            } else {
                palette.thumb_bg
            }))
            .border_2()
            .border_color(rgba(if pressed {
                palette.thumb_hover_border
            } else {
                palette.thumb_border
            }))
            .shadow(thumb_shadow(pressed));
        if enabled && !pressed {
            let hover_bg = palette.thumb_hover_bg;
            let hover_border = palette.thumb_hover_border;
            knob = knob.group_hover(group.clone(), move |s| {
                s.bg(rgba(hover_bg)).border_color(rgba(hover_border))
            });
        }
        if ring {
            knob = knob.child(focus_outline(0.0, 2.0, &c).rounded_full());
        }

        let fill = (position > 0.0).then(|| {
            let fill = div()
                .absolute()
                .bottom_0()
                .rounded_full()
                .bg(rgba(palette.fill_bg));
            let fill = if mirrored {
                fill.right_0()
            } else {
                fill.left_0()
            };
            if vertical {
                fill.w_full().h(gpui::relative(position))
            } else {
                fill.h_full().w(gpui::relative(position))
            }
        });
        let groove = div()
            .absolute()
            .rounded_full()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(rgba(palette.track_bg))
                    .border_1()
                    .border_color(rgba(palette.track_border)),
            )
            .children(fill);
        let groove = if vertical {
            groove.top_0().bottom_0().left(across(GROOVE)).w(px(GROOVE))
        } else {
            groove.left_0().right_0().top(across(GROOVE)).h(px(GROOVE))
        };

        let recorder = drag.clone();
        let mut root = div()
            .id(self.id.clone())
            .group(group)
            .aria_label(self.label.clone())
            .relative()
            .map(|root| {
                if vertical {
                    root.w(px(thickness)).flex_shrink_0()
                } else {
                    root.h(px(thickness)).min_w(px(HANDLE_PRESSED)).flex_1()
                }
            })
            .child(groove)
            .child(
                canvas(
                    move |bounds, _, cx| recorder.update(cx, |d, _| d.bounds = Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        let travel = div().absolute().top_0().left_0();
        root = root.child(if vertical {
            travel.right_0().bottom(px(handle)).child(
                div()
                    .absolute()
                    .top(gpui::relative(1.0 - position))
                    .child(knob),
            )
        } else {
            travel
                .bottom_0()
                .right(px(handle))
                .child(div().absolute().left(gpui::relative(from_left)).child(knob))
        });
        if let Some(focus) = &focus {
            root = root.track_focus(focus);
        }
        let on_change = self.on_change.filter(|_| enabled);
        root = accessible_slider(root, value, (min, max), step, on_change.clone());
        let Some(handler) = on_change else {
            return root;
        };

        let value_at = move |at: Point<Pixels>, bounds: Bounds<Pixels>| {
            if vertical {
                let fraction = slider_fraction(bounds.bottom() - at.y, bounds.size.height);
                snap(min + fraction * (max - min), min, max, step)
            } else {
                let x = if mirrored {
                    bounds.left() + bounds.right() - at.x
                } else {
                    at.x
                };
                slider_value_at(x, bounds, min, max, step)
            }
        };
        let press = drag.clone();
        let press_handler = Rc::clone(&handler);
        root = root.on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                let bounds = press.read(cx).bounds;
                press.update(cx, |d, _| d.pressed = true);
                if let Some(bounds) = bounds {
                    press_handler(value_at(event.position, bounds), window, cx);
                }
                window.refresh();
            },
        );
        let moving = drag.clone();
        let move_handler = Rc::clone(&handler);
        root = root.child(window_drag_listeners(
            move |position, window, cx| {
                let drag = moving.read(cx);
                if let Some(bounds) = drag.bounds.filter(|_| drag.pressed) {
                    move_handler(value_at(position, bounds), window, cx);
                }
            },
            move |window, cx| {
                if drag.update(cx, |d, _| std::mem::take(&mut d.pressed)) {
                    window.refresh();
                }
            },
        ));
        let key_handler = Rc::clone(&handler);
        root = root.on_key_down(move |event: &KeyDownEvent, window, cx| {
            let next = match event.keystroke.key.as_str() {
                "left" if mirrored => value + key_step,
                "right" if mirrored => value - key_step,
                "left" | "down" => value - key_step,
                "right" | "up" => value + key_step,
                "pagedown" => value - key_step * 10.0,
                "pageup" => value + key_step * 10.0,
                "home" => min,
                "end" => max,
                _ => return,
            };
            key_handler(snap(next, min, max, step), window, cx);
            cx.stop_propagation();
        });
        if self.wheel {
            root = root.on_scroll(move |event: &ScrollEvent, window, cx| {
                let dy = match event.delta {
                    ScrollDelta::Lines(lines) => lines.y,
                    ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 20.0,
                };
                if dy.abs() >= 0.5 {
                    handler(
                        snap(value + f64::from(dy.signum()) * key_step, min, max, step),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }
            });
        }
        root
    }
}

/// A rounded-pill progress bar with an accent fill; `None` sweeps an indeterminate pill across it.
#[derive(IntoElement)]
pub struct ProgressBar {
    id: ElementId,
    aria_label: Option<SharedString>,
    fraction: Option<f32>,
    height: f32,
    full_width: bool,
}

const PROGRESS_HEIGHT: f32 = 6.0;
const INDETERMINATE_CYCLE: f32 = 1.4;
const BUSY_TURN: f32 = 1.2;
const BUSY_ARC_STEPS: usize = 16;

impl ProgressBar {
    pub fn new(id: impl Into<ElementId>, fraction: Option<f32>) -> Self {
        Self {
            id: id.into(),
            aria_label: None,
            fraction: fraction.map(|f| f.clamp(0.0, 1.0)),
            height: PROGRESS_HEIGHT,
            full_width: false,
        }
    }

    /// Expands the bar to fill its parent's width at the standard sleek bar height.
    pub fn fusion(mut self) -> Self {
        self.height = PROGRESS_HEIGHT;
        self.full_width = true;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
}

fn indeterminate_sweep(phase: f32) -> (f32, f32) {
    let t = phase.rem_euclid(1.0);
    let eased = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
    let width = 0.24 + 0.14 * (t * std::f32::consts::PI).sin();
    let start = -width + (1.0 + width) * eased;
    (start, width)
}

impl RenderOnce for ProgressBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.fraction.is_none() {
            window.request_animation_frame();
        }
        let c = ControlColours::active(cx);
        let palette = slider_palette(true, &c);
        let rtl = program_direction(cx).is_rtl();
        let track = div()
            .id(self.id)
            .role(accesskit::Role::ProgressIndicator)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(1.0)
            .when_some(self.fraction, |track, fraction| {
                track.aria_numeric_value(f64::from(fraction))
            })
            .when_some(self.aria_label, |track, label| track.aria_label(label))
            .relative()
            .h(px(self.height))
            .map(|track| {
                if self.full_width {
                    track.w_full()
                } else {
                    track.min_w(px(60.0))
                }
            })
            .rounded_full()
            .bg(rgba(palette.track_bg))
            .overflow_hidden();

        let fill = match self.fraction {
            Some(fraction) if fraction > 0.0 => Some(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .map(|bar| if rtl { bar.right_0() } else { bar.left_0() })
                    .w(relative(fraction))
                    .rounded_full()
                    .bg(rgba(c.accent)),
            ),
            Some(_) => None,
            None => {
                let (start, width) = indeterminate_sweep(animation_phase(INDETERMINATE_CYCLE));
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .w(relative(width))
                        .map(|bar| {
                            if rtl {
                                bar.right(relative(start))
                            } else {
                                bar.left(relative(start))
                            }
                        })
                        .rounded_full()
                        .bg(rgba(c.accent)),
                )
            }
        };

        track.children(fill).child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .border_1()
                .border_color(rgba(if c.high_contrast {
                    c.line
                } else {
                    with_opacity(c.control, 0.25)
                })),
        )
    }
}

/// qt-final's turning `run-busy` icon.
#[derive(IntoElement)]
pub struct BusyIcon {
    size: f32,
}

impl BusyIcon {
    pub fn new(size: f32) -> Self {
        Self { size }
    }
}

impl RenderOnce for BusyIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let colours = [(rgba(c.text), 0.75), (rgba(c.accent), 0.25)];
        let turned = animation_phase(BUSY_TURN);
        window.request_animation_frame();
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let unit = bounds.size.width / 16.0;
                let at = |turn: f32| {
                    let angle = turn * std::f32::consts::TAU;
                    bounds.center() + point(unit * 6.5 * angle.cos(), unit * 6.5 * angle.sin())
                };
                let mut from = turned;
                for (colour, share) in colours {
                    let mut arc = PathBuilder::stroke(unit);
                    arc.move_to(at(from));
                    for step in 1..=BUSY_ARC_STEPS {
                        arc.line_to(at(from + share * step as f32 / BUSY_ARC_STEPS as f32));
                    }
                    from += share;
                    if let Ok(path) = arc.build() {
                        window.paint_path(path, colour);
                    }
                }
            },
        )
        .size(px(self.size))
        .flex_shrink_0()
    }
}

/// How far an endless animation of `seconds` is, from 0 to 1.
fn animation_phase(seconds: f32) -> f32 {
    (animation_clock() % seconds) / seconds
}

fn animation_clock() -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f32()
}

/// The position of a scroll bar thumb: offset and length along a track of `track` pixels.
pub fn scroll_thumb(
    track: f32,
    viewport: f32,
    content: f32,
    offset: f32,
    minimum: f32,
) -> (f32, f32) {
    if content <= viewport || track <= 0.0 {
        return (0.0, track.max(0.0));
    }
    let length = (track * viewport / content).max(minimum.min(track));
    let travel = track - length;
    let range = content - viewport;
    let at = (offset / range).clamp(0.0, 1.0) * travel;
    (at, length)
}

/// Which look a [`ScrollBar`] takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScrollBarStyle {
    /// Fusion's default: a 6 px line-coloured thumb at 75 % opacity, no track, at least as long as
    /// the bar is wide (`minimumSize: width / height`), shown while hovered, dragged or scrolled
    /// with the wheel unless [`ScrollBar::always_on`].
    #[default]
    Fusion,
    /// qt-final's `GridScrollBars`: a 6 px field-coloured track with a line border and a muted
    /// thumb at 60 % (90 % hovered or dragged), always shown.
    Grid,
}

/// What a [`ScrollBar`] scrolls.
#[derive(Clone)]
pub enum Scrolled {
    Content(gpui::ScrollHandle),
    List(gpui::ListState),
}

impl From<&gpui::ScrollHandle> for Scrolled {
    fn from(handle: &gpui::ScrollHandle) -> Self {
        Self::Content(handle.clone())
    }
}

impl From<&gpui::ListState> for Scrolled {
    fn from(list: &gpui::ListState) -> Self {
        Self::List(list.clone())
    }
}

impl Scrolled {
    fn viewport_height(&self) -> f32 {
        f32::from(match self {
            Self::Content(handle) => handle.bounds().size.height,
            Self::List(list) => list.viewport_bounds().size.height,
        })
    }

    fn hidden_height(&self) -> f32 {
        f32::from(match self {
            Self::Content(handle) => handle.max_offset().y,
            Self::List(list) => list.max_offset_for_scrollbar().y,
        })
    }

    fn offset(&self) -> Point<Pixels> {
        match self {
            Self::Content(handle) => handle.offset(),
            Self::List(list) => list.scroll_px_offset_for_scrollbar(),
        }
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        match self {
            Self::Content(handle) => handle.set_offset(offset),
            Self::List(list) => list.set_offset_from_scrollbar(offset),
        }
    }

    fn drag_started(&self) {
        if let Self::List(list) = self {
            list.scrollbar_drag_started();
        }
    }

    fn drag_ended(&self) {
        if let Self::List(list) = self {
            list.scrollbar_drag_ended();
        }
    }
}

/// A vertical scroll bar, painted and dragged the way Qt did.
#[derive(IntoElement)]
pub struct ScrollBar {
    id: ElementId,
    handle: Scrolled,
    style: ScrollBarStyle,
    thickness: f32,
    always_on: bool,
}

const SCROLL_BAR_OPACITY: f32 = 0.75;
const SCROLL_BAR_STAY: Duration = Duration::from_millis(450);
const SCROLL_BAR_FADE: Duration = Duration::from_millis(200);

#[derive(Default)]
struct ScrollDrag {
    grab: Option<f32>,
    track: Option<Bounds<Pixels>>,
    hovered: bool,
    fade_start: Option<Instant>,
    fade: Option<Task<()>>,
}

impl ScrollDrag {
    fn in_use(&self) -> bool {
        self.grab.is_some() || self.hovered
    }

    fn fade_later(&mut self, cx: &mut Context<Self>) {
        self.fade_start = Some(cx.background_executor().now() + SCROLL_BAR_STAY);
        self.fade = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SCROLL_BAR_STAY).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
        cx.notify();
    }

    fn visibility(&self, now: Instant) -> f32 {
        if self.in_use() {
            return 1.0;
        }
        self.fade_start.map_or(0.0, |start| {
            let faded = now.saturating_duration_since(start).as_secs_f32();
            (1.0 - faded / SCROLL_BAR_FADE.as_secs_f32()).max(0.0)
        })
    }

    fn is_fading(&self, now: Instant) -> bool {
        !self.in_use()
            && self
                .fade_start
                .is_some_and(|start| now >= start && now < start + SCROLL_BAR_FADE)
    }
}

struct ThumbGeometry {
    at: f32,
    length: f32,
    content: f32,
    viewport: f32,
}

fn thumb_geometry(handle: &Scrolled, track: Bounds<Pixels>, minimum: f32) -> Option<ThumbGeometry> {
    let viewport = handle.viewport_height();
    let content = viewport + handle.hidden_height();
    if content <= viewport + 0.5 {
        return None;
    }
    let offset = -f32::from(handle.offset().y);
    let (at, length) = scroll_thumb(
        f32::from(track.size.height),
        viewport,
        content,
        offset,
        minimum,
    );
    Some(ThumbGeometry {
        at,
        length,
        content,
        viewport,
    })
}

impl ScrollBar {
    pub const THICKNESS: f32 = 6.0;

    pub fn vertical(id: impl Into<ElementId>, scrolled: impl Into<Scrolled>) -> Self {
        Self {
            id: id.into(),
            handle: scrolled.into(),
            style: ScrollBarStyle::Fusion,
            thickness: Self::THICKNESS,
            always_on: false,
        }
    }

    /// QML's `policy: ScrollBar.AlwaysOn`.
    pub fn always_on(mut self) -> Self {
        self.always_on = true;
        self
    }

    /// The thumb's width; a bar whose QML sets `width: 6` keeps Fusion's padding and draws 2 px.
    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = thickness;
        self
    }

    pub fn style(mut self, style: ScrollBarStyle) -> Self {
        self.style = style;
        self
    }

    /// Lays the bar over the edge of the relative container it is put in.
    pub fn at_edge(self) -> EdgeScrollBar {
        EdgeScrollBar(self)
    }

    fn fades(&self) -> bool {
        self.style == ScrollBarStyle::Fusion && !self.always_on
    }
}

/// A [`ScrollBar`] over the edge where a line ends, as QML's attached `ScrollBar.vertical`.
#[derive(IntoElement)]
pub struct EdgeScrollBar(ScrollBar);

impl RenderOnce for EdgeScrollBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .end_for(program_direction(cx), px(0.0))
            .child(self.0)
    }
}

/// Puts `list` into `area` with `bar` at its edge.
pub fn scroll_area(area: gpui::Div, list: impl IntoElement, bar: ScrollBar) -> gpui::Div {
    area.relative().child(list).child(bar.at_edge())
}

impl RenderOnce for ScrollBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let thickness = self.thickness;
        let fades = self.fades();
        let drag = window.use_keyed_state(self.id.clone(), cx, |_, _| ScrollDrag::default());
        let pad = match self.style {
            ScrollBarStyle::Fusion => 2.0,
            ScrollBarStyle::Grid => 0.0,
        };
        let minimum = match self.style {
            ScrollBarStyle::Fusion => thickness + 2.0 * pad,
            ScrollBarStyle::Grid => 24.0,
        };
        let state = drag.read(cx);
        let (thumb_colour, thumb_opacity) = match self.style {
            ScrollBarStyle::Fusion if self.always_on => (c.line, SCROLL_BAR_OPACITY),
            ScrollBarStyle::Fusion => {
                let now = cx.background_executor().now();
                if state.is_fading(now) {
                    window.request_animation_frame();
                }
                (c.line, SCROLL_BAR_OPACITY * state.visibility(now))
            }
            ScrollBarStyle::Grid => (
                if state.grab.is_some() {
                    c.text
                } else {
                    c.muted
                },
                if state.in_use() { 0.9 } else { 0.6 },
            ),
        };
        let thumb_ink = rgba(with_opacity(thumb_colour, thumb_opacity));

        let recorder = drag.clone();
        let painter = self.handle.clone();
        let wheel = drag.clone();
        let lane = div().relative().size_full().child(
            canvas(
                move |bounds, _, cx| recorder.update(cx, |d, _| d.track = Some(bounds)),
                move |track, _, window, _| {
                    if let Some(g) = thumb_geometry(&painter, track, minimum) {
                        let thumb = Bounds::new(
                            point(track.origin.x, track.origin.y + px(g.at)),
                            size(track.size.width, px(g.length)),
                        );
                        window.paint_quad(
                            gpui::fill(thumb, gpui::Hsla::from(thumb_ink))
                                .corner_radii(gpui::Corners::all(px(thickness / 2.0))),
                        );
                    }
                    if !fades {
                        return;
                    }
                    window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let before = painter.offset().y;
                        let (painter, wheel) = (painter.clone(), wheel.clone());
                        cx.defer(move |cx| {
                            if painter.offset().y != before {
                                wheel.update(cx, |d, cx| d.fade_later(cx));
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_full(),
        );
        let hover = drag.clone();
        let mut bar = div()
            .id(self.id)
            .w(px(thickness + 2.0 * pad))
            .h_full()
            .p(px(pad))
            .flex_shrink_0()
            .on_hover(move |hovered: &bool, _, cx| {
                let hovered = *hovered;
                hover.update(cx, |d, cx| {
                    d.hovered = hovered;
                    if fades {
                        d.fade_later(cx);
                    } else {
                        cx.notify();
                    }
                });
            });
        if self.style == ScrollBarStyle::Grid {
            bar = bar
                .rounded(px(thickness / 2.0))
                .bg(rgba(c.field))
                .border_1()
                .border_color(rgba(c.line));
        }
        let handle = self.handle.clone();
        let press = drag.clone();
        bar = bar.on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                let Some(track) = press.read(cx).track else {
                    return;
                };
                let Some(g) = thumb_geometry(&handle, track, minimum) else {
                    return;
                };
                let y = f32::from(event.position.y - track.origin.y);
                let grab = if y >= g.at && y <= g.at + g.length {
                    y - g.at
                } else {
                    g.length / 2.0
                };
                press.update(cx, |d, _| d.grab = Some(grab));
                handle.drag_started();
                scroll_to(&handle, y - grab, track, g.length, g.content, g.viewport);
                window.refresh();
                cx.stop_propagation();
            },
        );
        let moving = drag.clone();
        let handle = self.handle;
        let dropped = handle.clone();
        bar = bar.child(window_drag_listeners(
            move |position, window, cx| {
                let state = moving.read(cx);
                if let (Some(grab), Some(track)) = (state.grab, state.track)
                    && let Some(g) = thumb_geometry(&handle, track, minimum)
                {
                    let y = f32::from(position.y - track.origin.y);
                    scroll_to(&handle, y - grab, track, g.length, g.content, g.viewport);
                    window.refresh();
                }
            },
            move |window, cx| {
                drag.update(cx, |d, cx| {
                    if d.grab.take().is_some() {
                        dropped.drag_ended();
                        if fades {
                            d.fade_later(cx);
                        }
                        window.refresh();
                    }
                });
            },
        ));
        bar.child(lane)
    }
}

fn scroll_to(
    handle: &Scrolled,
    thumb_top: f32,
    track: Bounds<Pixels>,
    length: f32,
    content: f32,
    viewport: f32,
) {
    let travel = f32::from(track.size.height) - length;
    let fraction = if travel > 0.0 {
        (thumb_top / travel).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut offset = handle.offset();
    offset.y = px(-(fraction * (content - viewport)));
    handle.set_offset(Point {
        x: offset.x,
        y: offset.y,
    });
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, PlatformInput, TestAppContext};

    use hikari_i18n::Pseudo;

    use super::*;
    use crate::theme_bridge::ensure_theme_initialized;
    use crate::{I18nEntity, I18nHandle};

    struct SliderAt(f64, f64);

    impl Render for SliderAt {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.entity();
            let slider = Slider::new("slider", self.0, 0.0, 100.0)
                .step(self.1)
                .on_change(move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.0 = value;
                        cx.notify();
                    });
                });
            div()
                .size_full()
                .child(div().flex().w(px(100.0 + HANDLE)).child(slider))
        }
    }

    #[gpui::test]
    fn click_released_before_the_next_paint_ends_the_drag(cx: &mut TestAppContext) {
        cx.update(ensure_theme_initialized);
        let (view, cx) = cx.add_window_view(|_, _| SliderAt(0.0, 1.0));
        cx.run_until_parked();
        let half = HANDLE / 2.0;
        let position = point(px(50.0 + half), px(half));
        cx.update(|window, cx| {
            let down = MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            };
            let up = MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        });
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.0), 50.0);

        let elsewhere = point(px(80.0 + half), px(200.0));
        cx.simulate_mouse_down(elsewhere, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(elsewhere, MouseButton::Left, Modifiers::default());
        assert_eq!(view.read_with(cx, |view, _| view.0), 50.0);
        cx.simulate_mouse_up(elsewhere, MouseButton::Left, Modifiers::default());

        cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(elsewhere, MouseButton::Left, Modifiers::default());
        assert_eq!(view.read_with(cx, |view, _| view.0), 80.0);
    }

    #[gpui::test]
    fn a_mirrored_slider_counts_its_steps_from_its_least_value(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ensure_theme_initialized(cx);
            let i18n = cx.new(|cx| {
                let mut i18n = I18nEntity::bundled();
                i18n.set_pseudo(Pseudo::RightToLeft, cx);
                i18n
            });
            cx.set_global(I18nHandle(i18n));
        });
        let (view, cx) = cx.add_window_view(|_, _| SliderAt(50.0, 3.0));
        cx.run_until_parked();
        let half = HANDLE / 2.0;
        for (x, expected) in [(100.0 + half, 0.0), (75.0 + half, 24.0), (half, 99.0)] {
            let at = point(px(x), px(half));
            cx.simulate_click(at, Modifiers::default());
            assert_eq!(view.read_with(cx, |view, _| view.0), expected, "x {x}");
        }
    }

    struct UprightSlider(f64);

    impl Render for UprightSlider {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.entity();
            let slider = Slider::new("slider", self.0, 100.0, 0.0)
                .vertical()
                .step(1.0)
                .on_change(move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.0 = value;
                        cx.notify();
                    });
                });
            div()
                .size_full()
                .child(div().flex().h(px(100.0 + HANDLE)).child(slider))
        }
    }

    #[gpui::test]
    fn an_upright_slider_grows_towards_its_top(cx: &mut TestAppContext) {
        cx.update(ensure_theme_initialized);
        let (view, cx) = cx.add_window_view(|_, _| UprightSlider(50.0));
        cx.run_until_parked();
        let half = HANDLE / 2.0;
        for (y, expected) in [(half, 0.0), (25.0 + half, 25.0), (100.0 + half, 100.0)] {
            let at = point(px(10.0), px(y));
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            assert_eq!(view.read_with(cx, |view, _| view.0), expected, "y {y}");
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        }
    }

    #[gpui::test]
    fn a_scroll_bar_stays_a_moment_after_use_and_then_fades(cx: &mut TestAppContext) {
        let bar = cx.new(|_| ScrollDrag::default());
        let visibility = |cx: &mut TestAppContext| {
            let now = cx.background_executor.now();
            bar.read_with(cx, |bar, _| bar.visibility(now))
        };
        let wait = |cx: &mut TestAppContext, ms| {
            cx.background_executor
                .advance_clock(Duration::from_millis(ms));
        };
        assert_eq!(visibility(cx), 0.0);

        bar.update(cx, |bar, _| bar.grab = Some(0.0));
        wait(cx, 5000);
        assert_eq!(visibility(cx), 1.0);

        bar.update(cx, |bar, cx| {
            bar.grab = None;
            bar.fade_later(cx);
        });
        wait(cx, 440);
        assert_eq!(visibility(cx), 1.0);
        bar.update(cx, |bar, cx| bar.fade_later(cx));
        wait(cx, 440);
        assert_eq!(visibility(cx), 1.0);
        wait(cx, 110);
        assert!((visibility(cx) - 0.5).abs() < 0.01);
        wait(cx, 100);
        assert_eq!(visibility(cx), 0.0);
    }

    #[test]
    fn slider_and_scroll_bar_geometry_follow_track_and_thumb_invariants() {
        let half = HANDLE / 2.0;
        let track = Bounds::new(
            point(px(100.0), px(0.0)),
            size(px(100.0 + HANDLE), px(HANDLE_PRESSED)),
        );
        assert_eq!(
            slider_value_at(px(100.0 + half), track, 0.0, 100.0, 1.0),
            0.0
        );
        assert_eq!(
            slider_value_at(px(150.0 + half), track, 0.0, 100.0, 1.0),
            50.0
        );
        assert_eq!(slider_value_at(px(400.0), track, 0.0, 100.0, 1.0), 100.0);
        assert_eq!(
            slider_value_at(px(124.0 + half), track, 0.0, 10.0, 5.0),
            0.0
        );
        assert_eq!(
            slider_value_at(px(130.0 + half), track, 0.0, 10.0, 5.0),
            5.0
        );

        let (start_0, width_0) = indeterminate_sweep(0.0);
        let (start_mid, width_mid) = indeterminate_sweep(0.5);
        let (start_end, width_end) = indeterminate_sweep(0.999);
        assert!((start_0 + width_0).abs() < 1e-4);
        assert!(width_mid > width_0 && width_mid > width_end);
        assert!(start_mid > 0.0 && start_mid + width_mid < 1.0);
        assert!(start_end > 0.99);

        assert_eq!(scroll_thumb(100.0, 100.0, 80.0, 0.0, 24.0), (0.0, 100.0));
        assert_eq!(scroll_thumb(100.0, 100.0, 400.0, 0.0, 24.0), (0.0, 25.0));
        assert_eq!(scroll_thumb(100.0, 100.0, 400.0, 300.0, 24.0), (75.0, 25.0));
        assert_eq!(
            scroll_thumb(100.0, 100.0, 10_000.0, 9_900.0, 24.0),
            (76.0, 24.0)
        );
    }

    #[test]
    fn slider_palette_preserves_contrast_across_all_builtin_themes() {
        use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

        let picks = ThemePicks::default();
        for builtin in BuiltinTheme::ALL {
            let colours = ControlColours::from_theme(&builtin_resolved(builtin, &picks));
            let enabled = slider_palette(true, &colours);
            assert!(
                enabled.fill_bg.contrast_ratio(colours.panel) >= 3.0,
                "{builtin:?}: active slider fill must meet 3:1 contrast against panel"
            );
            assert!(
                enabled.thumb_border.contrast_ratio(enabled.thumb_bg) >= 3.0,
                "{builtin:?}: slider thumb border must meet 3:1 contrast against thumb surface"
            );
            assert!(
                enabled
                    .thumb_hover_border
                    .contrast_ratio(enabled.thumb_hover_bg)
                    >= 3.0,
                "{builtin:?}: hovered slider thumb border must meet 3:1 contrast"
            );
            let disabled = slider_palette(false, &colours);
            assert_ne!(disabled.thumb_border, enabled.thumb_border);
        }
    }
}
