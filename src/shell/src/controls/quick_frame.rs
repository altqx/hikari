use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, Bounds, BoxShadow, Context,
    Div, Entity, EntityId, FocusHandle, Focusable as _, FontWeight, Global, IntoElement, Keystroke,
    Pixels, SharedString, Stateful, Window, WindowId, anchored, deferred, div, point, prelude::*,
    px, relative,
};
use gpui_component::input::{Input, InputState};
use hikari_a11y::AnnouncementHostHandle;
use hikari_dock::focus_is_in_dock;
use hikari_i18n::FluentArgs;
use hikari_theme::Colour;

use super::button::{ClickHandler, ToolButton};
use super::style::{CONTROL_HEIGHT, ControlColours, RADIUS, body_text, rgba, with_opacity};
use super::surface::list_surface;
use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _, program_direction};
use crate::key_router::menu_is_open;
use crate::menu_hosts::dialog_host_for;
use crate::seams_adapters::I18nHandle;

pub(super) const PADDING: f32 = 6.0;
pub(super) const TITLE: f32 = 30.0;
pub(super) const FIELD: f32 = 28.0;
pub(super) const SMALL_TEXT: f32 = 12.0;
const FIELD_INSET: f32 = 14.0;
const BUSY_SWEEP: Duration = Duration::from_millis(900);
const OVERLAY_PRIORITY: usize = 3;

type CancelOpen = Rc<dyn Fn(&mut Window, &mut App)>;

struct OpenInput {
    view: EntityId,
    window: AnyWindowHandle,
    cancel: CancelOpen,
    field: FocusHandle,
}

#[derive(Default)]
struct OpenInputHandle(Option<OpenInput>);

impl Global for OpenInputHandle {}

/// Cancels the quick pick or input box open in this window, as `view` opens in its place.
pub(super) fn replace_open<V: 'static>(
    view: &Entity<V>,
    field: FocusHandle,
    cancel: fn(&mut V, &mut Window, &mut Context<V>),
    window: &mut Window,
    cx: &mut App,
) {
    let weak = view.downgrade();
    let opened = OpenInput {
        view: view.entity_id(),
        window: window.window_handle(),
        cancel: Rc::new(move |window, cx| {
            let _ = weak.update(cx, |view, cx| cancel(view, window, cx));
        }),
        field,
    };
    let before = cx.default_global::<OpenInputHandle>().0.replace(opened);
    if let Some(before) = before
        && before.view != view.entity_id()
        && before.window == window.window_handle()
    {
        (before.cancel)(window, cx);
    }
}

pub(super) fn forget_open(view: EntityId, cx: &mut App) {
    let open = &mut cx.default_global::<OpenInputHandle>().0;
    open.take_if(|open| open.view == view);
}

/// Whether a quick pick or input box is open in `window`. The keys are for it until it closes.
pub(crate) fn quick_input_is_open(window: WindowId, cx: &App) -> bool {
    open_input_in(window, cx).is_some()
}

fn open_input_in(window: WindowId, cx: &App) -> Option<&OpenInput> {
    let open = cx.try_global::<OpenInputHandle>()?.0.as_ref();
    open.filter(|open| open.window.window_id() == window)
}

/// The field of the open quick pick or input box while the keys would go to the panels behind it.
fn field_without_keys(window: &Window, cx: &App) -> Option<FocusHandle> {
    let id = window.window_handle().window_id();
    let open = open_input_in(id, cx)?;
    let is_behind = window.focused(cx).is_none() || focus_is_in_dock(window, cx);
    let is_covered = menu_is_open(id, cx)
        || dialog_host_for(id, cx).is_some_and(|dialogs| dialogs.read(cx).is_modal_open());
    (is_behind && !is_covered).then(|| open.field.clone())
}

/// Takes the focus back from the panels. For each frame that shows an open quick pick or input box.
pub(super) fn keep_focus(window: &mut Window, cx: &mut App) {
    window.defer(cx, |window, cx| {
        if window.is_window_active()
            && let Some(field) = field_without_keys(window, cx)
        {
            window.focus(&field, cx);
        }
    });
}

/// Sends a key that would go to the panels behind an open quick pick or input box to its field.
pub(crate) fn give_key_to_quick_input(ks: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    if ks.is_modifier_key() {
        return false;
    }
    let Some(field) = field_without_keys(window, cx) else {
        return false;
    };
    window.focus(&field, cx);
    let ks = ks.clone();
    window.defer(cx, move |window, cx| {
        window.dispatch_keystroke(ks, cx);
    });
    true
}

/// Where a quick pick or input box opens, in window coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QuickPlace {
    /// Centred, `hang_from` px below the window's top edge.
    Top { hang_from: f32 },
    /// Under `control`, or over it when there is more room there, kept inside the panel `within`.
    At {
        control: Bounds<Pixels>,
        within: Bounds<Pixels>,
    },
}

impl Default for QuickPlace {
    fn default() -> Self {
        Self::Top { hang_from: 8.0 }
    }
}

impl QuickPlace {
    pub(super) fn width(self, window: &Window) -> f32 {
        match self {
            Self::Top { .. } => {
                (f32::from(window.viewport_size().width) - 48.0).clamp(360.0, 600.0)
            }
            Self::At { within, .. } => (f32::from(within.size.width) - 16.0).clamp(280.0, 360.0),
        }
    }

    fn corner(self, width: f32, height: f32, window: &Window) -> (f32, f32) {
        let viewport = window.viewport_size();
        match self {
            Self::Top { hang_from } => (
                ((f32::from(viewport.width) - width) / 2.0).round(),
                hang_from,
            ),
            Self::At { control, within } => {
                let left = f32::from(control.left())
                    .min(f32::from(within.right()) - width - 8.0)
                    .max(f32::from(within.left()) + 8.0);
                let above = f32::from(control.top());
                let below = f32::from(viewport.height - control.bottom());
                let top = if above >= below {
                    (above - height - 4.0).max(0.0)
                } else {
                    f32::from(control.bottom()) + 4.0
                };
                (left, top)
            }
        }
    }
}

pub(super) fn quick_panel(
    id: &'static str,
    width: f32,
    c: &ControlColours,
    cx: &App,
) -> Stateful<Div> {
    list_surface(c)
        .id(id)
        .occlude()
        .w(px(width))
        .p(px(PADDING - 1.0))
        .flex()
        .flex_col()
        .text_size(body_text(cx))
        .text_color(rgba(c.text))
        .child(crate::covers_web_views())
        .when(!c.high_contrast, |panel| {
            panel.shadow(vec![BoxShadow {
                color: rgba(with_opacity(Colour::from_rgb(0, 0, 0), 0.25)).into(),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            }])
        })
}

pub(super) fn place_panel(
    panel: impl IntoElement,
    place: QuickPlace,
    width: f32,
    height: f32,
    window: &Window,
) -> AnyElement {
    let (left, top) = place.corner(width, height, window);
    deferred(anchored().position(point(px(left), px(top))).child(panel))
        .with_priority(OVERLAY_PRIORITY)
        .into_any_element()
}

pub(super) struct TitleRow<'a> {
    pub title: &'a str,
    pub step: &'a str,
    pub owner: &'a str,
    pub back: Option<ClickHandler>,
    pub trailing: Vec<AnyElement>,
    pub end_margin: f32,
}

impl TitleRow<'_> {
    pub fn is_shown(&self) -> bool {
        self.back.is_some()
            || !self.trailing.is_empty()
            || [self.title, self.step, self.owner]
                .iter()
                .any(|text| !text.is_empty())
    }

    pub fn render(self, c: &ControlColours, cx: &App) -> Div {
        let end = [self.step, self.owner]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("  ");
        let dir = program_direction(cx);
        let trailing = div()
            .flex_none()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(PADDING))
            .when(!end.is_empty(), |row| {
                row.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(SharedString::from(end)),
                )
            })
            .children(self.trailing);
        div()
            .w_full()
            .h(px(TITLE))
            .flex_none()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .children(self.back.map(|back| {
                ToolButton::new("quickBack", "chevron-left", text(cx, "quick-pick-back"))
                    .tip(text(cx, "quick-pick-back-alt-left"))
                    .no_focus()
                    .on_click(move |event, window, cx| back(event, window, cx))
            }))
            .child(
                side_margins(div(), PADDING, 12.0, dir)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_align_by(self.title)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(self.title.to_owned())),
            )
            .child(side_margins(trailing, 0.0, self.end_margin, dir))
    }
}

pub(super) fn side_margins(element: Div, start: f32, end: f32, dir: LayoutDirection) -> Div {
    let (left, right) = if dir.is_rtl() {
        (end, start)
    } else {
        (start, end)
    };
    element.ml(px(left)).mr(px(right))
}

pub(super) struct QuickField<'a> {
    pub id: &'static str,
    pub state: &'a Entity<InputState>,
    pub label: SharedString,
    pub description: SharedString,
    pub busy: bool,
    pub error: bool,
    pub trailing: Option<AnyElement>,
}

impl QuickField<'_> {
    pub fn render(self, c: &ControlColours, window: &Window, cx: &App) -> impl IntoElement {
        let focused = self.state.focus_handle(cx).is_focused(window);
        let border = if self.error {
            c.danger
        } else if focused {
            c.accent
        } else {
            c.line
        };
        div()
            .id(self.id)
            .relative()
            .w_full()
            .h(px(FIELD))
            .flex_none()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .rounded(px(RADIUS))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(border))
            .child(
                Input::new(self.state)
                    .appearance(false)
                    .px(px(0.0))
                    .py(px(0.0))
                    .mx(px(FIELD_INSET - 1.0))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .text_size(body_text(cx))
                    .text_color(rgba(c.text))
                    .aria_label(self.label)
                    .aria_description(self.description),
            )
            .children(
                self.trailing
                    .map(|trailing| div().flex_none().w(px(CONTROL_HEIGHT)).child(trailing)),
            )
            .when(self.busy, |field| {
                field.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .h(px(2.0))
                        .w(relative(1.0 / 3.0))
                        .bg(rgba(c.accent))
                        .with_animation(
                            "quickBusy",
                            Animation::new(BUSY_SWEEP).repeat(),
                            |bar, at| bar.left(relative(at * 2.0 / 3.0)),
                        ),
                )
            })
    }
}

pub(super) fn text(cx: &App, id: &str) -> SharedString {
    cx.try_global::<I18nHandle>()
        .map_or_else(
            || id.to_owned(),
            |i18n| i18n.0.read(cx).get(id).into_owned(),
        )
        .into()
}

pub(super) fn text_with(cx: &App, id: &str, args: &FluentArgs<'_>) -> SharedString {
    cx.try_global::<I18nHandle>()
        .map_or_else(|| id.to_owned(), |i18n| i18n.0.read(cx).format(id, args))
        .into()
}

pub(crate) fn announce(text: impl Into<SharedString>, assertive: bool, cx: &mut App) {
    let Some(host) = cx
        .try_global::<AnnouncementHostHandle>()
        .map(|handle| handle.0.clone())
    else {
        return;
    };
    let text = text.into();
    host.update(cx, |host, cx| {
        if assertive {
            host.announce_assertive(text, cx);
        } else {
            host.announce_polite(text, cx);
        }
    });
}
