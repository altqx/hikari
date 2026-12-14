use std::borrow::Cow;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use hikari_shell::controls::ScrollBar;
use hikari_shell::{
    BODY_TEXT_SIZE, DialogButton, DialogButtonRole, DialogHost, DialogSpec, I18nHandle,
    LocaleDirectionExt as _, active_theme, colour_to_rgba, type_role_size,
};
use hikari_theme::ThemeMetrics;

const ROW_HEIGHT: f32 = 28.0;
const VISIBLE_ROWS: usize = 8;
const LIST_WIDTH: f32 = 352.0;
const TAKE: &str = "take";

/// One row of qt-final's `ListChooser`: the text and an optional muted detail.
pub(super) struct ChoiceRow {
    pub text: String,
    pub detail: String,
}

/// qt-final's `ListChooser` dialog: a line of text over a framed list, Enter or a double click
/// takes the current row.
struct ListChooser {
    text: String,
    rows: Vec<ChoiceRow>,
    current: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    measured: bool,
    dialogs: Entity<DialogHost>,
}

impl ListChooser {
    fn take(&mut self, cx: &mut Context<Self>) {
        self.dialogs
            .update(cx, |dialogs, cx| dialogs.choose(Some(TAKE), cx));
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.current = row.min(self.rows.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.current, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        match event.keystroke.key.as_str() {
            "up" => self.select(self.current.saturating_sub(1), cx),
            "down" => self.select(self.current + 1, cx),
            "home" => self.select(0, cx),
            "end" => self.select(last, cx),
            "pageup" => self.select(self.current.saturating_sub(VISIBLE_ROWS), cx),
            "pagedown" => self.select(self.current + VISIBLE_ROWS, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for ListChooser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let focused = self.focus.is_focused(window);
        let visible = self.rows.len().min(VISIBLE_ROWS) as f32;
        let list = uniform_list(
            "list-chooser-rows",
            self.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let roles = active_theme(cx).roles;
                range
                    .map(|i| {
                        let row = &this.rows[i];
                        let current = i == this.current;
                        div()
                            .id(("list-chooser-row", i))
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .px(px(8.0))
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .gap(px(10.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .when(current, |d| {
                                d.bg(colour_to_rgba(roles.accent()))
                                    .text_color(colour_to_rgba(roles.on_accent()))
                            })
                            .when(!current, |d| {
                                d.hover(|s| s.bg(colour_to_rgba(roles.hover())))
                            })
                            .child(div().flex_1().min_w_0().truncate().child(row.text.clone()))
                            .when(!row.detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .when(!current, |d| {
                                            d.text_color(colour_to_rgba(roles.muted()))
                                        })
                                        .child(row.detail.clone()),
                                )
                            })
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                this.select(i, cx);
                                if event.click_count() >= 2 {
                                    this.take(cx);
                                }
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_w_0()
        .h(px(visible * ROW_HEIGHT));
        let scrolls = self.rows.len() > VISIBLE_ROWS;
        let bar_handle = self.scroll.0.borrow().base_handle.clone();
        if scrolls && !self.measured {
            self.measured = true;
            // MUST KILL: ScrollBar reads the list's extent while rendering, before the first layout sets it.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        div()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .text_size(type_role_size(BODY_TEXT_SIZE))
            .text_align_for(dir)
            .when(!self.text.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(4.0))
                        .text_size(type_role_size(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.text.clone()),
                )
            })
            .child(
                div()
                    .id("list-chooser")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .w(px(LIST_WIDTH))
                    .p(px(3.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(if focused {
                        roles.focus()
                    } else {
                        roles.line()
                    }))
                    .flex()
                    .flex_row_for(dir)
                    .child(list)
                    .when(scrolls, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .h(px(visible * ROW_HEIGHT))
                                .child(ScrollBar::vertical("list-chooser-scroll", &bar_handle)),
                        )
                    }),
            )
    }
}

/// What qt-final's `ListChooser.choose` is given.
pub(super) struct Choice {
    pub title_ftl: &'static str,
    pub text: String,
    pub rows: Vec<ChoiceRow>,
    pub accept_ftl: &'static str,
}

/// Opens qt-final's `ListChooser` as a dialog; `done` gets the taken row, or `None` on Cancel.
pub(super) fn choose(
    dialogs: Entity<DialogHost>,
    choice: Choice,
    done: impl FnOnce(Option<usize>, &mut App) + 'static,
    cx: &mut App,
) {
    let Choice {
        title_ftl,
        text,
        rows,
        accept_ftl,
    } = choice;
    let host = dialogs.clone();
    let chooser = cx.new(|cx| ListChooser {
        text,
        rows,
        current: 0,
        focus: cx.focus_handle(),
        scroll: UniformListScrollHandle::new(),
        measured: false,
        dialogs: host,
    });
    let taken = chooser.clone();
    let list_focus = chooser.read(cx).focus.clone();
    let spec = DialogSpec::new("listChooser", title_ftl)
        .body(chooser)
        .buttons(vec![
            DialogButton {
                id: Cow::Borrowed("cancel"),
                label_ftl: Cow::Borrowed("main-window-cancel"),
                role: DialogButtonRole::Cancel,
            },
            DialogButton {
                id: Cow::Borrowed(TAKE),
                label_ftl: Cow::Borrowed(accept_ftl),
                role: DialogButtonRole::Primary,
            },
        ])
        .initial_focus(list_focus)
        .on_close(move |button, cx| {
            let row = (button == Some(TAKE)).then(|| taken.read(cx).current);
            done(row, cx);
        });
    dialogs.update(cx, |dialogs, cx| dialogs.open(spec, cx));
}
