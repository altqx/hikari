use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Anchor, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, accesskit, anchored, canvas, deferred, div, point,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{Enter, Escape, InputEvent, InputState, MoveDown, MoveUp};
use hikari_fonts::FontFamilyFilter;
use hikari_theme::IconBridge;

use crate::controls::{CONTROL_HEIGHT, ControlColours, TextField, announce, rgba};
use crate::{I18nHandle, LocaleChanged};

const FAMILY_ROW_HEIGHT: f32 = 28.0;
const FAMILY_ROWS_SHOWN: usize = 12;
const ROOM_BELOW: f32 = 160.0;
const WINDOW_MARGIN: f32 = 6.0;

/// The families of a [`FontFamilyBoxView`]: those that match what was typed, and whether the list
/// is open.
pub struct FontFamilyBoxState {
    filter: FontFamilyFilter,
    text: String,
    typed: bool,
    popup_open: bool,
    highlighted_index: Option<usize>,
}

impl FontFamilyBoxState {
    pub fn new(families: Vec<String>) -> Self {
        let mut filter = FontFamilyFilter::new();
        filter.set_families(families);
        Self {
            filter,
            text: String::new(),
            typed: false,
            popup_open: false,
            highlighted_index: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn popup_open(&self) -> bool {
        self.popup_open
    }

    pub fn shown(&self) -> &[String] {
        self.filter.matches()
    }

    pub fn highlighted_index(&self) -> Option<usize> {
        self.highlighted_index
    }

    fn open_all(&mut self) {
        self.filter.set_text("");
        self.popup_open = true;
        self.highlighted_index = self.filter.row(&self.text);
    }

    fn edited(&mut self, text: &str) {
        self.text = text.to_owned();
        self.typed = true;
        self.filter.set_text(text);
        self.popup_open = true;
        self.highlighted_index = (!self.filter.is_empty()).then_some(0);
    }

    fn step(&mut self, by: isize) {
        if !self.popup_open {
            self.open_all();
        } else if !self.filter.is_empty() {
            let last = self.filter.len() - 1;
            let next = self
                .highlighted_index
                .map_or(-1, |at| at as isize)
                .saturating_add(by);
            self.highlighted_index = Some(next.max(0).min(last as isize) as usize);
        }
    }

    fn close(&mut self) {
        self.popup_open = false;
        self.highlighted_index = None;
    }

    fn pick(&mut self, family: &str) {
        self.text = family.to_owned();
        self.typed = false;
        self.close();
    }

    /// The highlighted family, or the text while none is.
    fn chosen(&self) -> String {
        let highlighted = self.highlighted_index.filter(|_| self.popup_open);
        highlighted
            .and_then(|at| self.filter.get(at))
            .unwrap_or(&self.text)
            .to_owned()
    }

    /// Closes the list and gives the installed family that the typed text names, if it names one.
    fn left(&mut self) -> Option<String> {
        self.close();
        self.filter.set_text("");
        let at = self.filter.row(&self.text).filter(|_| self.typed)?;
        self.filter.get(at).map(str::to_owned)
    }
}

/// What [`FontFamilyBoxView`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontFamilyBoxEvent {
    /// A family was chosen from the list or with Enter, or typed in full.
    Picked(String),
    /// The box was left with this text in it.
    EditingFinished(String),
}

/// qt-final's `FontFamilyBox`: a text field whose list shows the matching families, each in its
/// own face.
pub struct FontFamilyBoxView {
    state: FontFamilyBoxState,
    input: Entity<InputState>,
    label: Option<SharedString>,
    description: SharedString,
    width: Option<Pixels>,
    font: Option<(SharedString, f32)>,
    height: f32,
    disabled: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FontFamilyBoxEvent> for FontFamilyBoxView {}

impl FontFamilyBoxView {
    pub fn new(families: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = vec![cx.subscribe_in(&input, window, Self::input_event)];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            state: FontFamilyBoxState::new(families),
            input,
            label: None,
            description: SharedString::default(),
            width: Some(px(260.0)),
            font: None,
            height: CONTROL_HEIGHT,
            disabled: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn with_width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// Fills its container's width, as qt-final's `Layout.fillWidth` boxes do.
    pub fn fill(mut self) -> Self {
        self.width = None;
        self
    }

    pub fn with_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.label = Some(label.into());
        cx.notify();
    }

    pub fn state(&self) -> &FontFamilyBoxState {
        &self.state
    }

    pub fn set_font(&mut self, family: impl Into<SharedString>, size: f32) {
        self.font = Some((family.into(), size));
    }

    pub fn set_height(&mut self, height: f32) {
        self.height = height;
    }

    pub fn set_disabled(&mut self, disabled: bool) {
        self.disabled = disabled;
    }

    pub fn set_families(&mut self, families: Vec<String>, cx: &mut Context<Self>) {
        self.state.filter.set_families(families);
        cx.notify();
    }

    pub fn set_description(&mut self, description: String) {
        self.description = description.into();
    }

    pub fn set_placeholder(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).presentation().placeholder().as_ref() != text {
            let text = SharedString::from(text.to_owned());
            self.input
                .update(cx, |input, cx| input.set_placeholder(text, window, cx));
        }
    }

    /// Shows `text`, unless something is being typed.
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.typed || self.state.text == text {
            return;
        }
        self.state.text = text.to_owned();
        self.show_text(window, cx);
    }

    /// What was typed since the last pick, as the box reports it when it is left.
    pub fn take_typed(&mut self) -> Option<String> {
        let typed = self.state.typed;
        let family = self.state.left();
        self.state.typed = false;
        typed.then(|| family.unwrap_or_else(|| self.state.text.clone()))
    }

    fn show_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.state.text.clone();
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    fn input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value();
                self.state.edited(&text);
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            InputEvent::Focus | InputEvent::PressEnter { .. } => {}
            InputEvent::Blur => {
                if let Some(family) = self.state.left() {
                    self.pick(&family, window, cx);
                } else {
                    self.state.typed = false;
                    cx.emit(FontFamilyBoxEvent::EditingFinished(self.state.text.clone()));
                }
            }
        }
        cx.notify();
    }

    fn pick(&mut self, family: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.state.pick(family);
        self.show_text(window, cx);
        cx.emit(FontFamilyBoxEvent::Picked(family.to_owned()));
        cx.notify();
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.popup_open {
            self.state.close();
        } else {
            self.state.open_all();
            self.show_highlighted(ScrollStrategy::Center);
        }
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let opened = !self.state.popup_open;
        self.state.step(by);
        self.show_highlighted(if opened {
            ScrollStrategy::Center
        } else {
            ScrollStrategy::Nearest
        });
        announce(self.state.chosen(), false, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn show_highlighted(&self, strategy: ScrollStrategy) {
        if let Some(at) = self.state.highlighted_index {
            self.scroll.scroll_to_item(at, strategy);
        }
    }

    fn arrow(&self, c: &ControlColours, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let hover = rgba(c.hover);
        let name = cx
            .try_global::<I18nHandle>()
            .map(|i18n| i18n.0.read(cx).get("fonts-show-fonts").into_owned())
            .unwrap_or_default();
        let icon = IconBridge::try_global(cx).and_then(|bridge| {
            bridge.icon_element("chevron-down", px(12.0), c.muted, c.muted, false, window)
        });
        div()
            .id("font-family-box-arrow")
            .role(accesskit::Role::Button)
            .aria_label(name)
            .aria_expanded(self.state.popup_open)
            .size(px(self.height - 2.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .when(self.state.popup_open, |el| el.bg(rgba(c.pressed)))
            .when(!self.disabled, |el| {
                el.hover(move |s| s.bg(hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.toggle(window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_a11y_action(accesskit::Action::Click, {
                        let this = cx.entity().downgrade();
                        move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| this.toggle(window, cx));
                        }
                    })
            })
            .children(icon)
    }

    fn popup(
        &self,
        c: &ControlColours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let field = self.bounds.get();
        let under = f32::from(window.viewport_size().height - field.bottom()) - WINDOW_MARGIN;
        let over = f32::from(field.top()) - WINDOW_MARGIN;
        let below = under >= ROOM_BELOW || under >= over;
        let room = (FAMILY_ROW_HEIGHT + 2.0).max(if below { under } else { over });
        let count = self.state.shown().len();
        let rows = count.clamp(1, FAMILY_ROWS_SHOWN) as f32;
        let height = (rows * FAMILY_ROW_HEIGHT + 2.0).min(room);
        let (corner, at) = if below {
            (Anchor::TopLeft, point(field.left(), field.bottom()))
        } else {
            (Anchor::BottomLeft, field.origin)
        };
        let list = div()
            .id("font-family-box-popup")
            .occlude()
            .child(crate::covers_web_views())
            .w(field.size.width)
            .h(px(height))
            .p(px(1.0))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.field))
            .text_color(rgba(c.text))
            .role(accesskit::Role::ListBox)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if !this.bounds.get().contains(&event.position) {
                    this.state.close();
                    cx.notify();
                }
            }));
        let list = if count == 0 {
            let no_match = cx
                .try_global::<I18nHandle>()
                .map(|i18n| {
                    i18n.0
                        .read(cx)
                        .get("fonts-no-installed-font-matches")
                        .into_owned()
                })
                .unwrap_or_default();
            list.child(
                div()
                    .id("font-family-box-no-match")
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(8.0))
                    .text_color(rgba(c.muted))
                    .child(div().truncate().child(SharedString::from(no_match))),
            )
        } else {
            let select = rgba(c.select);
            let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|at| {
                        let family = this.state.filter.get(at)?.to_owned();
                        let on = this.state.highlighted_index == Some(at);
                        Some(this.row(at, family, on.then_some(select), cx))
                    })
                    .collect()
            });
            list.child(
                uniform_list("font-family-box-list", count, rows)
                    .track_scroll(&self.scroll)
                    .size_full(),
            )
        };
        deferred(anchored().anchor(corner).position(at).child(list)).with_priority(1)
    }

    fn row(
        &self,
        at: usize,
        family: String,
        highlight: Option<gpui::Rgba>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let picked = family.clone();
        div()
            .id(("font-family-box-item", at))
            .role(accesskit::Role::ListBoxOption)
            .aria_label(SharedString::from(family.clone()))
            .h(px(FAMILY_ROW_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .px(px(8.0))
            .text_size(px(15.0))
            .font_family(SharedString::from(family.clone()))
            .when_some(highlight, |el, colour| el.bg(colour))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.state.highlighted_index = Some(at);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.pick(&picked, window, cx)))
            .child(div().truncate().child(SharedString::from(family)))
    }
}

impl Focusable for FontFamilyBoxView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for FontFamilyBoxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let mut field = TextField::new("font-family-box", &self.input)
            .disabled(self.disabled)
            .aria_description(self.description.clone())
            .height(self.height)
            .trailing(self.arrow(&c, window, cx), self.height);
        if let Some((family, size)) = self.font.clone() {
            field = field.font(family, size);
        }
        if let Some(label) = self.label.clone() {
            field = field.aria_label(label);
        }
        let drawn = Rc::clone(&self.bounds);
        div()
            .relative()
            .map(|el| match self.width {
                Some(width) => el.w(width),
                None => el.w_full(),
            })
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(-1, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                let family = this.state.chosen();
                this.pick(&family, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.state.popup_open {
                    this.state.close();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                canvas(move |bounds, _, _| drawn.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(field)
            .when(self.state.popup_open && !self.disabled, |el| {
                el.child(self.popup(&c, window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    struct Dialog {
        family: Entity<FontFamilyBoxView>,
        accepted: bool,
    }

    impl Render for Dialog {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, _| {
                    this.accepted |= event.keystroke.key == "enter";
                }))
                .child(self.family.clone())
        }
    }

    #[gpui::test]
    fn enter_takes_the_highlighted_family_and_leaves_the_dialog_open(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let (dialog, cx) = cx.add_window_view(|window, cx| {
            let families = ["Arial", "DejaVu Math", "DejaVu Sans"].map(str::to_owned);
            Dialog {
                family: cx.new(|cx| FontFamilyBoxView::new(families.to_vec(), window, cx)),
                accepted: false,
            }
        });
        let family = dialog.read_with(cx, |dialog, _| dialog.family.clone());
        family.update_in(cx, |family, window, cx| {
            window.focus(&family.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        cx.simulate_input("DejaVu");
        cx.simulate_keystrokes("down enter");

        family.read_with(cx, |family, cx| {
            assert_eq!(family.state().text(), "DejaVu Sans");
            assert_eq!(family.input.read(cx).value(), "DejaVu Sans");
            assert!(!family.state().popup_open());
        });
        assert!(!dialog.read_with(cx, |dialog, _| dialog.accepted));
    }

    #[test]
    fn typed_text_becomes_a_family_only_when_it_names_an_installed_one() {
        let families = ["Arial", "Arial Narrow", "Noto Sans"].map(str::to_owned);
        let mut state = FontFamilyBoxState::new(families.to_vec());
        state.edited("ari");
        assert_eq!(state.shown().len(), 2);
        assert_eq!(state.chosen(), "Arial");
        state.step(1);
        assert_eq!(state.chosen(), "Arial Narrow");
        assert_eq!(state.left(), None);
        assert_eq!(state.text(), "ari");

        state.edited("noto sans");
        assert_eq!(state.left().as_deref(), Some("Noto Sans"));

        state.pick("Arial");
        assert_eq!(state.left(), None);
        state.step(1);
        assert_eq!((state.shown().len(), state.chosen().as_str()), (3, "Arial"));
    }
}
