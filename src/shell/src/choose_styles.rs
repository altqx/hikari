use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable as _, FontFeatures,
    KeyDownEvent, Pixels, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, accesskit, div, prelude::*, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;

use crate::adapters::I18nEntity;
use crate::controls::{
    Button, CheckBox, ControlColours, Popover, ScrollBar, TextField, control_focus, icon_element,
    rgba,
};
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};

const ROW_HEIGHT: f32 = 22.0;
const SHOWN_ROWS: f32 = 8.0;
const LIST_MARGIN: f32 = 3.0;
const MIN_LIST_HEIGHT: f32 = 28.0;
const SEARCH_WIDTH: f32 = 236.0;
const COUNT_TEXT: f32 = 12.0;

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// Events emitted by [`ChooseStylesPopover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChooseStylesEvent {
    /// The checked styles, after each change in a chooser without an action button.
    Changed(Vec<String>),
    /// Esc in a chooser without an action button: the names it opened with, to put back.
    Reverted(Vec<String>),
    /// The action button's styles.
    Acted(Vec<String>),
}

/// qt-final's `ChooseStyles`: a popover with a searched check list of styles. Render it anywhere
/// in the window; it draws nothing while closed.
pub struct ChooseStylesPopover {
    i18n: Entity<I18nEntity>,
    anchor: Option<Bounds<Pixels>>,
    names: Vec<String>,
    counts: BTreeMap<String, usize>,
    checked: HashSet<String>,
    original: Vec<String>,
    action_text: Option<SharedString>,
    opened: bool,
    search: Entity<InputState>,
    current: Option<usize>,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    return_focus: Option<FocusHandle>,
    _search_sub: Subscription,
}

impl EventEmitter<ChooseStylesEvent> for ChooseStylesPopover {}

impl ChooseStylesPopover {
    pub fn new(i18n: Entity<I18nEntity>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let search_sub =
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.make_current(0, cx),
                InputEvent::PressEnter { .. } => this.confirm(window, cx),
                _ => {}
            });
        Self {
            i18n,
            anchor: None,
            names: Vec::new(),
            counts: BTreeMap::new(),
            checked: HashSet::new(),
            original: Vec::new(),
            action_text: None,
            opened: false,
            search,
            current: None,
            list_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            return_focus: None,
            _search_sub: search_sub,
        }
    }

    pub const fn is_open(&self) -> bool {
        self.opened
    }

    /// Opens below `anchor`, a button's bounds in window coordinates, or centred without one.
    /// `counts` puts a number after a style. With `action_text` nothing is reported until that
    /// button is pressed.
    #[expect(
        clippy::too_many_arguments,
        reason = "the options of qt-final's openFor()"
    )]
    pub fn open_for(
        &mut self,
        anchor: Option<Bounds<Pixels>>,
        names: Vec<String>,
        checked: Vec<String>,
        counts: BTreeMap<String, usize>,
        action_text: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.anchor = anchor;
        self.checked = checked.iter().cloned().collect();
        self.checked.retain(|name| names.contains(name));
        self.names = names;
        self.original = checked;
        self.counts = counts;
        self.action_text = action_text;
        self.return_focus = window.focused(cx);
        self.opened = true;
        let placeholder = self.text("main-window-search-styles", cx);
        self.search.update(cx, |search, cx| {
            search.set_placeholder(placeholder, window, cx);
            search.set_value("", window, cx);
        });
        self.make_current(0, cx);
    }

    fn text(&self, key: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(key).into_owned().into()
    }

    fn shown(&self, cx: &App) -> Vec<&String> {
        let wanted = self.search.read(cx).value().trim().to_lowercase();
        self.names
            .iter()
            .filter(|name| wanted.is_empty() || name.to_lowercase().contains(&wanted))
            .collect()
    }

    fn checked_names(&self) -> Vec<String> {
        let checked = |name: &&String| self.checked.contains(*name);
        self.names.iter().filter(checked).cloned().collect()
    }

    fn make_current(&mut self, index: usize, cx: &mut Context<Self>) {
        let last = self.shown(cx).len().checked_sub(1);
        self.current = last.map(|last| index.min(last));
        if let Some(current) = self.current {
            self.scroll.scroll_to_item(current, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn report_change(&mut self, cx: &mut Context<Self>) {
        if self.action_text.is_none() {
            cx.emit(ChooseStylesEvent::Changed(self.checked_names()));
        }
        cx.notify();
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(name) = self.shown(cx).get(index).map(|name| (*name).clone()) else {
            return;
        };
        if !self.checked.remove(&name) {
            self.checked.insert(name);
        }
        self.report_change(cx);
    }

    fn check_shown(&mut self, check: bool, cx: &mut Context<Self>) {
        let shown: Vec<String> = self.shown(cx).into_iter().cloned().collect();
        if check {
            self.checked.extend(shown);
        } else {
            for name in &shown {
                self.checked.remove(name);
            }
        }
        self.report_change(cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
        std::mem::take(&mut self.opened)
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.action_text.is_none() {
            self.close(window, cx);
        } else if !self.checked.is_empty() && self.close(window, cx) {
            cx.emit(ChooseStylesEvent::Acted(self.checked_names()));
        }
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close(window, cx) && self.action_text.is_none() {
            cx.emit(ChooseStylesEvent::Reverted(self.original.clone()));
        }
    }

    fn on_search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" => {
                window.focus(&self.list_focus, cx);
                self.make_current(self.current.unwrap_or(0), cx);
            }
            "enter" => self.confirm(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current.unwrap_or(0);
        match event.keystroke.key.as_str() {
            "up" => self.make_current(current.saturating_sub(1), cx),
            "down" => self.make_current(current + 1, cx),
            "space" => self.toggle(current, cx),
            "enter" => self.confirm(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let hover = rgba(c.hover);
        let list_focused = self.list_focus.is_focused(window);
        let shown = self.shown(cx);
        range
            .filter_map(|index| Some((index, *shown.get(index)?)))
            .map(|(index, name)| {
                let checked = self.checked.contains(name);
                let highlighted = list_focused && self.current == Some(index);
                let (ink, count_ink) = if highlighted {
                    (c.on_accent, c.on_accent)
                } else {
                    (c.text, c.muted)
                };
                let count = self.counts.get(name).map(|count| {
                    div()
                        .flex_shrink_0()
                        .mt(px(2.0))
                        .text_size(px(COUNT_TEXT))
                        .font_features(tabular_figures())
                        .text_color(rgba(count_ink))
                        .child(count.to_string())
                });
                div()
                    .id(("choose-styles-row", index))
                    .role(accesskit::Role::CheckBox)
                    .aria_label(name.clone())
                    .aria_toggled(checked.into())
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .pt(px(2.0))
                    .ps_for(dir, px(3.0))
                    .pe_for(dir, px(12.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .text_color(rgba(ink))
                    .when(highlighted, |row| row.bg(rgba(c.accent)))
                    .when(!highlighted, |row| row.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.make_current(index, cx);
                        this.toggle(index, cx);
                    }))
                    .child(
                        CheckBox::new(("choose-styles-check", index), "")
                            .checked(checked)
                            .no_focus(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .children(count)
            })
            .collect()
    }

    fn list(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let count = self.shown(cx).len();
        let content = count as f32 * ROW_HEIGHT;
        let height =
            (content.min(SHOWN_ROWS * ROW_HEIGHT) + 2.0 * LIST_MARGIN).max(MIN_LIST_HEIGHT);
        let border = if self.list_focus.is_focused(window) {
            c.focus
        } else {
            c.line
        };
        let focus = control_focus(
            &"choose-styles-list".into(),
            Some(self.list_focus.clone()),
            true,
            window,
            cx,
        );
        let empty = (count == 0).then(|| {
            let key = if self.names.is_empty() {
                "main-window-no-styles"
            } else {
                "main-window-no-style-matches"
            };
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgba(c.muted))
                .child(self.text(key, cx))
        });
        let rows = uniform_list("choose-styles-rows", count, cx.processor(Self::rows))
            .track_scroll(&self.scroll)
            .flex_1()
            .h_full();
        let inset = px(LIST_MARGIN - 1.0);
        let bar = (content + 2.0 * LIST_MARGIN > height).then(|| {
            div()
                .absolute()
                .top(inset)
                .bottom(inset)
                .end_for(program_direction(cx), inset)
                .child(
                    ScrollBar::vertical("choose-styles-bar", &self.scroll.0.borrow().base_handle)
                        .always_on(),
                )
        });
        div()
            .id("choose-styles-list")
            .role(accesskit::Role::List)
            .aria_label(self.text("main-window-choose-styles", cx))
            .track_focus(&focus)
            .on_key_down(cx.listener(Self::on_list_key))
            .w_full()
            .h(px(height))
            .relative()
            .p(inset)
            .flex()
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(border))
            .map(|list| match empty {
                Some(empty) => list.child(empty),
                None => list.child(rows).children(bar),
            })
    }

    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let none_shown = self.shown(cx).is_empty();
        let mut args = FluentArgs::new();
        args.set("arg1", self.checked.len());
        args.set("arg2", self.names.len());
        let selected = self.i18n.read(cx).format("main-window-of-selected", &args);
        let button = |id: &'static str, icon: &'static str, key: &str, check: bool| {
            Button::new(id, self.text(key, cx))
                .icon(icon)
                .flat()
                .disabled(none_shown)
                .on_click(cx.listener(move |this, _, _, cx| this.check_shown(check, cx)))
        };
        let dir = program_direction(cx);
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .child(button(
                "choose-styles-all",
                "select-all",
                "main-window-select-all",
                true,
            ))
            .child(button(
                "choose-styles-none",
                "clear",
                "main-window-none",
                false,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .whitespace_nowrap()
                    .font_features(tabular_figures())
                    .text_color(rgba(c.muted))
                    .child(selected),
            )
    }
}

impl Render for ChooseStylesPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            return div();
        }
        let c = ControlColours::active(cx);
        let mut search = TextField::new("choose-styles-search", &self.search)
            .aria_label(self.text("main-window-search-styles", cx));
        if let Some(icon) = icon_element("search", 16.0, c.muted, false, window, cx) {
            search = search.leading(icon, 7.0, 27.0);
        }
        let act = self.action_text.clone().map(|text| {
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .justify_end()
                .child(
                    Button::new("choose-styles-act", text)
                        .primary()
                        .disabled(self.checked.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                )
        });
        let keep = cx.entity().downgrade();
        let revert = keep.clone();
        div().child(
            Popover::new(
                "choose-styles",
                self.anchor,
                self.text("main-window-choose-styles", cx),
            )
            .initial_focus(&self.search.read(cx).focus_handle(cx))
            .on_keep(move |window, cx| {
                let _ = keep.update(cx, |this, cx| this.close(window, cx));
            })
            .on_revert(move |window, cx| {
                let _ = revert.update(cx, |this, cx| this.revert(window, cx));
            })
            .child(
                div()
                    .min_w(px(SEARCH_WIDTH))
                    .capture_key_down(cx.listener(Self::on_search_key))
                    .child(search),
            )
            .child(self.list(window, cx))
            .child(self.buttons(cx))
            .children(act),
        )
    }
}
