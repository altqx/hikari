use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored, canvas, deferred,
    div, prelude::FluentBuilder as _, px,
};
use hikari_fonts::FontFamilyFilter;
use hikari_i18n::I18n;
use hikari_theme::IconBridge;

use crate::controls::{CONTROL_HEIGHT, ControlColours, FieldLook, field_frame, rgba};
use crate::{I18nEntity, I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _};

/// Reusable type-to-filter font family combobox state backed by [`FontFamilyFilter`].
pub struct FontFamilyBoxState {
    filter: FontFamilyFilter,
    text: String,
    popup_open: bool,
    highlighted_index: Option<usize>,
    browsed_family: String,
    picked_history: Vec<String>,
    i18n: Option<Entity<I18nEntity>>,
}

impl EventEmitter<String> for FontFamilyBoxState {}

impl FontFamilyBoxState {
    pub fn new(families: Vec<String>, i18n: Option<Entity<I18nEntity>>) -> Self {
        let mut filter = FontFamilyFilter::new();
        filter.set_families(families);
        Self {
            filter,
            text: String::new(),
            popup_open: false,
            highlighted_index: None,
            browsed_family: String::new(),
            picked_history: Vec::new(),
            i18n,
        }
    }

    pub fn set_families(&mut self, families: Vec<String>, cx: &mut Context<Self>) {
        self.filter.set_families(families);
        self.sync_highlight();
        cx.notify();
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.browsed_family = self.text.clone();
        cx.notify();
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

    pub fn browsed_family(&self) -> &str {
        &self.browsed_family
    }

    pub fn picked_history(&self) -> &[String] {
        &self.picked_history
    }

    pub fn shows_no_match(&self) -> bool {
        self.popup_open && self.filter.matches().is_empty()
    }

    pub fn no_match_label(&self, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx)
                .get("fonts-no-installed-font-matches")
                .into_owned()
        } else {
            I18n::bundled()
                .get("fonts-no-installed-font-matches")
                .into_owned()
        }
    }

    pub fn open_all(&mut self, cx: &mut Context<Self>) {
        self.filter.set_text("");
        self.popup_open = true;
        self.highlighted_index = self.filter.row(&self.text).or_else(|| {
            if self.filter.matches().is_empty() {
                None
            } else {
                Some(0)
            }
        });
        if let Some(idx) = self.highlighted_index
            && let Some(name) = self.filter.matches().get(idx)
        {
            self.browsed_family = name.clone();
        }
        cx.notify();
    }

    pub fn type_text(&mut self, input: &str, cx: &mut Context<Self>) {
        self.text.push_str(input);
        self.filter.set_text(self.text.clone());
        self.popup_open = true;
        self.sync_highlight();
        cx.notify();
    }

    pub fn clear_text(&mut self, cx: &mut Context<Self>) {
        self.text.clear();
        self.filter.set_text("");
        self.popup_open = true;
        self.sync_highlight();
        cx.notify();
    }

    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.filter.matches().len();
        if len == 0 {
            self.highlighted_index = None;
            return;
        }
        let next = match self.highlighted_index {
            Some(cur) => (cur as isize + delta).clamp(0, (len - 1) as isize) as usize,
            None => 0,
        };
        self.highlighted_index = Some(next);
        self.browsed_family = self.filter.matches()[next].clone();
        cx.notify();
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        self.text.pop();
        self.filter.set_text(self.text.clone());
        self.popup_open = true;
        self.sync_highlight();
        cx.notify();
    }

    pub fn pick(&mut self, family: String, cx: &mut Context<Self>) {
        self.text = family.clone();
        self.browsed_family = family.clone();
        self.popup_open = false;
        self.picked_history.push(family.clone());
        cx.emit(family);
        cx.notify();
    }

    pub fn press_escape(&mut self, cx: &mut Context<Self>) {
        self.popup_open = false;
        cx.notify();
    }

    pub fn press_return(&mut self, cx: &mut Context<Self>) -> String {
        let picked = self
            .highlighted_index
            .and_then(|idx| self.filter.matches().get(idx).cloned())
            .unwrap_or_else(|| self.text.clone());
        self.text = picked.clone();
        self.browsed_family = picked.clone();
        self.popup_open = false;
        self.picked_history.push(picked.clone());
        cx.emit(picked.clone());
        cx.notify();
        picked
    }

    fn sync_highlight(&mut self) {
        if self.filter.matches().is_empty() {
            self.highlighted_index = None;
        } else {
            self.highlighted_index = Some(0);
            self.browsed_family = self.filter.matches()[0].clone();
        }
    }
}

/// GPUI view for [`FontFamilyBoxState`]: a type-to-filter field whose list shows each family in its face.
pub struct FontFamilyBoxView {
    state: Entity<FontFamilyBoxState>,
    focus: FocusHandle,
    width: Option<Pixels>,
    drawn_width: Rc<Cell<Pixels>>,
    _subs: Vec<Subscription>,
}

const FAMILY_ROW_HEIGHT: f32 = 26.0;
const FAMILY_ROWS_SHOWN: usize = 12;

impl FontFamilyBoxView {
    pub fn new(state: Entity<FontFamilyBoxState>, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            state,
            focus: cx.focus_handle(),
            width: Some(px(260.0)),
            drawn_width: Rc::new(Cell::new(px(260.0))),
            _subs: subs,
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

    pub fn state(&self) -> &Entity<FontFamilyBoxState> {
        &self.state
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        self.state.update(cx, |st, cx| match ks.key.as_str() {
            "up" => st.step(-1, cx),
            "down" if !st.popup_open() => st.open_all(cx),
            "down" => st.step(1, cx),
            "enter" => {
                st.press_return(cx);
            }
            "escape" => st.press_escape(cx),
            "backspace" => st.backspace(cx),
            _ if !ks.modifiers.control && !ks.modifiers.platform => {
                if let Some(typed) = ks.key_char.as_deref().filter(|t| !t.is_empty()) {
                    st.type_text(typed, cx);
                }
            }
            _ => {}
        });
    }
}

impl Focusable for FontFamilyBoxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FontFamilyBoxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let c = ControlColours::active(cx);
        let muted = rgba(c.muted);
        let (text, popup_open, shown, highlighted, no_match) = {
            let st = self.state.read(cx);
            (
                st.text().to_owned(),
                st.popup_open(),
                st.shown().to_vec(),
                st.highlighted_index(),
                st.no_match_label(cx),
            )
        };
        let focused = self.focus.is_focused(window);
        let state = self.state.clone();
        let look = FieldLook {
            editing: focused || popup_open,
            ..FieldLook::default()
        };
        let face = field_frame(look, &c)
            .id("font-family-box")
            .track_focus(&self.focus)
            .map(|el| match self.width {
                Some(width) => el.w(width),
                None => el.w_full(),
            })
            .pl(px(8.0))
            .pr(px(24.0))
            .flex()
            .items_center()
            .text_align_for(dir)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key_down(event, cx)))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.state.update(cx, |st, cx| {
                    if st.popup_open() {
                        st.press_escape(cx);
                    } else {
                        st.open_all(cx);
                    }
                });
            }))
            .child(div().flex_1().truncate().child(SharedString::from(text)))
            .child({
                let drawn_width = Rc::clone(&self.drawn_width);
                canvas(
                    move |bounds, _, _| drawn_width.set(bounds.size.width),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .child(
                div()
                    .absolute()
                    .top(px(1.0))
                    .bottom(px(1.0))
                    .right(px(1.0))
                    .w(px(CONTROL_HEIGHT - 2.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(IconBridge::try_global(cx).and_then(|bridge| {
                        bridge.icon_element(
                            "chevron-down",
                            px(12.0),
                            c.muted,
                            c.muted,
                            false,
                            window,
                        )
                    })),
            );
        let mut root = div()
            .relative()
            .when(self.width.is_none(), |el| el.w_full())
            .child(face);
        if popup_open {
            let mut list = div()
                .id("font-family-box-popup")
                .occlude()
                .flex()
                .flex_col()
                .w(self.width.unwrap_or(self.drawn_width.get()))
                .max_h(px(FAMILY_ROW_HEIGHT * FAMILY_ROWS_SHOWN as f32 + 2.0))
                .overflow_y_scroll()
                .p(px(1.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(rgba(c.line))
                .bg(rgba(c.field))
                .shadow_md();
            if shown.is_empty() {
                list = list.child(
                    div()
                        .id("font-family-box-no-match")
                        .h(px(FAMILY_ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .px(px(8.0))
                        .text_color(muted)
                        .child(SharedString::from(no_match)),
                );
            }
            for (idx, family) in shown.into_iter().enumerate() {
                let on = highlighted == Some(idx);
                let (select, hover) = (rgba(c.select), rgba(c.hover));
                let pick = state.clone();
                let picked = family.clone();
                list = list.child(
                    div()
                        .id(("font-family-box-item", idx))
                        .h(px(FAMILY_ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .px(px(8.0))
                        .text_size(px(15.0))
                        .font_family(SharedString::from(family.clone()))
                        .when(on, |el| el.bg(select))
                        .hover(move |s| s.bg(hover))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            pick.update(cx, |st, cx| st.pick(picked.clone(), cx));
                        })
                        .child(SharedString::from(family)),
                );
            }
            let dismiss = state.clone();
            root = root.child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.0)).child(
                        div()
                            .pt(px(26.0))
                            .on_mouse_down_out(move |_, _, cx| {
                                dismiss.update(cx, |st, cx| st.press_escape(cx));
                            })
                            .child(list),
                    ),
                )
                .with_priority(1),
            );
        }
        root
    }
}
