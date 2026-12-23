use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ElementId, FocusHandle, FontWeight, Global, IntoElement, KeyDownEvent,
    ParentElement, Pixels, RenderOnce, SharedString, Window, accesskit, anchored, canvas, deferred,
    div, point, prelude::*, px,
};

use super::focus::control_scope;
use super::style::{ControlColours, rgba};
use super::surface::popover_surface;
use crate::i18n_layout::LocaleDirectionExt as _;

pub type PopoverHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default, Clone)]
struct OpenPopovers {
    next: Rc<Cell<u64>>,
    stack: Rc<RefCell<Vec<u64>>>,
}

impl Global for OpenPopovers {}

pub(crate) fn popover_is_open(cx: &App) -> bool {
    cx.try_global::<OpenPopovers>()
        .is_some_and(|open| !open.stack.borrow().is_empty())
}

struct PopoverState {
    focus: FocusHandle,
    focused: bool,
    return_focus: Option<FocusHandle>,
    level: u64,
    open: Rc<RefCell<Vec<u64>>>,
    height: Option<Pixels>,
}

impl PopoverState {
    fn is_topmost(&self) -> bool {
        self.open.borrow().last() == Some(&self.level)
    }
}

impl Drop for PopoverState {
    fn drop(&mut self) {
        self.open.borrow_mut().retain(|level| *level != self.level);
    }
}

/// qt-final's `Popover`: a panel 4 px below its anchor (above it when there is no room),
/// kept 8 px inside the window, 12 px padding, children 8 px apart under an optional
/// semibold title. Enter and a click outside keep, Esc reverts.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    anchor: Option<Bounds<Pixels>>,
    title: SharedString,
    show_title: bool,
    padding: f32,
    children: Vec<AnyElement>,
    initial_focus: Option<FocusHandle>,
    stays_open: bool,
    on_keep: Option<PopoverHandler>,
    on_revert: Option<PopoverHandler>,
}

impl Popover {
    pub const GAP: f32 = 4.0;
    pub const MARGIN: f32 = 8.0;

    /// `anchor` is the opening button's bounds in window coordinates; `None` centres it.
    pub fn new(
        id: impl Into<ElementId>,
        anchor: Option<Bounds<Pixels>>,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            anchor,
            title: title.into(),
            show_title: false,
            padding: 12.0,
            children: Vec::new(),
            initial_focus: None,
            stays_open: false,
            on_keep: None,
            on_revert: None,
        }
    }

    pub fn show_title(mut self, show: bool) -> Self {
        self.show_title = show;
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    pub fn initial_focus(mut self, focus: &FocusHandle) -> Self {
        self.initial_focus = Some(focus.clone());
        self
    }

    /// For a question that needs an answer: a press outside neither keeps nor reverts it.
    pub fn stays_open(mut self) -> Self {
        self.stays_open = true;
        self
    }

    pub fn on_keep(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_keep = Some(Rc::new(handler));
        self
    }

    pub fn on_revert(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_revert = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let state = window.use_keyed_state(self.id.clone(), cx, |window, cx| {
            let open = cx.default_global::<OpenPopovers>().clone();
            let level = open.next.get();
            open.next.set(level + 1);
            open.stack.borrow_mut().push(level);
            PopoverState {
                focus: cx.focus_handle(),
                focused: false,
                return_focus: window.focused(cx),
                level,
                open: open.stack,
                height: None,
            }
        });
        let (focus, focused, return_focus, height) = {
            let s = state.read(cx);
            (s.focus.clone(), s.focused, s.return_focus.clone(), s.height)
        };
        let measuring = self.anchor.is_some() && height.is_none();
        if !focused && !measuring {
            let first = self.initial_focus.clone().unwrap_or_else(|| focus.clone());
            window.defer(cx, move |window, cx| window.focus(&first, cx));
            state.update(cx, |s, _| s.focused = true);
        }
        let finish = |handler: Option<PopoverHandler>| -> PopoverHandler {
            let return_focus = return_focus.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                if let Some(handler) = &handler {
                    handler(window, cx);
                }
                if let Some(back) = &return_focus {
                    window.focus(back, cx);
                }
            })
        };
        let keep = finish(self.on_keep.clone());
        let revert = finish(self.on_revert.clone());
        let outside = keep.clone();
        let outside_state = state.downgrade();
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .text_color(rgba(c.text));
        if self.show_title && !self.title.is_empty() {
            column = column.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_align_by(&self.title)
                    .child(self.title.clone()),
            );
        }
        let panel = control_scope(
            popover_surface(&c)
                .id(self.id.clone())
                .role(accesskit::Role::Dialog)
                .aria_label(self.title.clone())
                .key_context(crate::TAKES_ESCAPE_KEY_CONTEXT)
                .track_focus(&focus)
                .when(!measuring, |panel| panel.occlude())
                .p(px(self.padding - 1.0))
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let ks = &event.keystroke;
                    if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.shift {
                        return;
                    }
                    match ks.key.as_str() {
                        "escape" => revert(window, cx),
                        "enter" => keep(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                })
                .when(!measuring && !self.stays_open, |panel| {
                    panel.on_mouse_down_out(move |_, window, cx| {
                        if outside_state
                            .upgrade()
                            .is_some_and(|state| state.read(cx).is_topmost())
                        {
                            outside(window, cx);
                        }
                    })
                })
                .child(column.children(self.children)),
        );
        let viewport = window.viewport_size();
        let backdrop = anchored().position(point(px(0.0), px(0.0))).child(
            div()
                .id((self.id.clone(), "backdrop"))
                .w(viewport.width)
                .h(viewport.height)
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        );
        let margin = px(Self::MARGIN);
        let placed = match self.anchor {
            Some(anchor) => {
                let gap = px(Self::GAP);
                let below = anchor.bottom() + gap;
                let y = match height {
                    Some(h)
                        if viewport.height - below - margin < h
                            && anchor.top() - gap - margin >= h =>
                    {
                        anchor.top() - gap - h
                    }
                    _ => below,
                };
                let recorder = state.downgrade();
                let measured = canvas(
                    move |bounds, window, cx| {
                        let Some(state) = recorder.upgrade() else {
                            return;
                        };
                        if state.read(cx).height != Some(bounds.size.height) {
                            state.update(cx, |s, _| s.height = Some(bounds.size.height));
                            window.defer(cx, |window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0();
                anchored()
                    .position(point(anchor.left(), y))
                    .snap_to_window_with_margin(margin)
                    .child(
                        div()
                            .relative()
                            .when(measuring, |panel| panel.opacity(0.0))
                            .child(panel)
                            .child(measured)
                            .when(measuring, |panel| {
                                panel.child(div().absolute().inset_0().occlude())
                            }),
                    )
                    .into_any_element()
            }
            None => anchored()
                .position(point(px(0.0), px(0.0)))
                .child(
                    div()
                        .w(viewport.width)
                        .h(viewport.height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(panel),
                )
                .into_any_element(),
        };
        deferred(div().child(backdrop).child(placed)).with_priority(2)
    }
}
