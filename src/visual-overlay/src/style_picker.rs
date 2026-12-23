use std::ops::Range;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    IntoElement, KeyDownEvent, Pixels, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::DraftChange;
use hikari_settings::WindowId;
use hikari_shell::controls::{ControlColours, Popover, ScrollBar, TextField, ToolButton, rgba};
use hikari_shell::{I18nHandle, LineStep, LocaleDirectionExt as _, program_direction, select_only};
use hikari_tools::style_manager::document_styles;

use crate::dialog_kit::InputsHome;
use crate::host::{editable_session_entity, session_entity, session_supports_visual_tools};
use crate::views::translate;

const FILTER_WIDTH: f32 = 248.0;
const STEP_BUTTON: f32 = 24.0;
const ROW_HEIGHT: f32 = 30.0;
const TALLEST_LIST: f32 = 240.0;

#[derive(Clone, PartialEq, Eq)]
struct StyleRow {
    name: String,
    font: String,
}

pub(crate) struct StylePicker {
    shell: WindowId,
    anchor: Option<Bounds<Pixels>>,
    home: InputsHome,
    filter: Option<(Entity<InputState>, Subscription)>,
    current: usize,
    stepping: bool,
    scroll: UniformListScrollHandle,
    return_focus: Option<FocusHandle>,
}

impl StylePicker {
    pub(crate) fn new(shell: WindowId) -> Self {
        Self {
            shell,
            anchor: None,
            home: InputsHome::default(),
            filter: None,
            current: 0,
            stepping: false,
            scroll: UniformListScrollHandle::new(),
            return_focus: None,
        }
    }

    pub(crate) fn open_for(
        &mut self,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.anchor = Some(button);
        self.return_focus = window.focused(cx);
        self.show_all_at(&self.line_style(cx), window, cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.anchor = None;
        cx.notify();
    }

    fn choose_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choose(window, cx) {
            self.close(cx);
            if let Some(focus) = self.return_focus.take() {
                window.focus(&focus, cx);
            }
        }
    }

    fn filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if self.home.moves_to(window) {
            self.filter = None;
        }
        let (filter, _) = self.filter.get_or_insert_with(|| {
            let placeholder = translate(cx, "styles-filter");
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let typed = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.make_current(this.current, cx);
                }
            });
            (filter, typed)
        });
        filter.clone()
    }

    fn show_all_at(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.filter(window, cx)
            .update(cx, |filter, cx| filter.set_value("", window, cx));
        let at = self.rows(cx).iter().position(|row| row.name == name);
        self.make_current(at.unwrap_or(0), cx);
    }

    fn line_style(&self, cx: &App) -> String {
        let style = session_entity(self.shell, cx).and_then(|entity| {
            let session = entity.read(cx);
            let active = session.selection().active?;
            let draft = session.draft_record().filter(|line| line.id == active);
            Some(match draft {
                Some(line) => line.style,
                None => session.session().document().line(active)?.style.clone(),
            })
        });
        String::from_utf8_lossy(&style.unwrap_or_default()).into_owned()
    }

    fn rows(&self, cx: &App) -> Vec<StyleRow> {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        session_entity(self.shell, cx)
            .and_then(|entity| document_styles(entity.read(cx).session()))
            .unwrap_or_default()
            .iter()
            .map(|style| StyleRow {
                name: text(&style.name),
                font: format!("{} · {}", text(&style.fontname), text(&style.fontsize)),
            })
            .collect()
    }

    fn shown_rows(&self, cx: &App) -> Vec<StyleRow> {
        let wanted = self
            .filter
            .as_ref()
            .map(|(filter, _)| filter.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let mut rows = self.rows(cx);
        rows.retain(|row| row.name.to_lowercase().contains(&wanted));
        rows
    }

    fn make_current(&mut self, index: usize, cx: &mut Context<Self>) {
        self.current = index.min(self.shown_rows(cx).len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.current, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn apply(&self, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(session) = editable_session_entity(self.shell, cx) else {
            return false;
        };
        if name.is_empty() || !session_supports_visual_tools(self.shell, cx) {
            return false;
        }
        let step = self
            .stepping
            .then(|| LineStep::of(&session, true, cx))
            .flatten();
        session.update(cx, |session, cx| {
            if let Some(step) = step {
                select_only(session, step.from, cx);
            }
            let Some(active) = session.selection().active else {
                return false;
            };
            let change = DraftChange {
                style: Some(name.as_bytes().to_vec()),
                ..DraftChange::default()
            };
            if !session.edit_draft(active, &change, cx) {
                return false;
            }
            session.commit_draft_to_selected(*b"Edit Line", false, None, None, cx);
            if session.draft_line().is_some() {
                return false;
            }
            if let Some((next, _)) = step.and_then(|step| step.next) {
                select_only(session, next, cx);
            }
            true
        })
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.shown_rows(cx).into_iter().nth(self.current) else {
            return false;
        };
        let applied = self.apply(&row.name, cx);
        if self.stepping && applied {
            self.show_all_at(&row.name, window, cx);
        }
        !self.stepping
    }

    fn step_back(&self, cx: &mut Context<Self>) {
        let Some(session) = session_entity(self.shell, cx) else {
            return;
        };
        let step = LineStep::of(&session, false, cx);
        if let Some((previous, _)) = step.and_then(|step| step.next) {
            session.update(cx, |session, cx| select_only(session, previous, cx));
        }
    }

    fn on_filter_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.make_current(self.current.saturating_sub(1), cx),
            "down" => self.make_current(self.current + 1, cx),
            "enter" if self.stepping && event.keystroke.modifiers.shift => self.step_back(cx),
            "enter" => self.choose_and_close(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn list_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let line_style = self.line_style(cx);
        let rows = self.shown_rows(cx);
        range
            .filter_map(|index| Some((index, rows.get(index)?.clone())))
            .map(|(index, StyleRow { name, font })| {
                let current = index == self.current;
                let (ink, font_ink) = if current {
                    (c.on_accent, c.on_accent)
                } else {
                    (c.text, c.muted)
                };
                div()
                    .id(("style-picker-row", index))
                    .role(gpui::accesskit::Role::ListItem)
                    .aria_label(format!("{name}, {}", font.replace(" · ", " ")))
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(6.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .text_color(rgba(ink))
                    .when(current, |row| row.bg(rgba(c.accent)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.make_current(index, cx);
                        this.choose_and_close(window, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_align_by(&name)
                            .when(name == line_style, |label| {
                                label.font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgba(font_ink))
                            .child(SharedString::from(font)),
                    )
            })
            .collect()
    }

    fn list(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let content = count as f32 * ROW_HEIGHT;
        let height = content.min(TALLEST_LIST);
        let bar = (content > height).then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .end_for(program_direction(cx), px(0.0))
                .child(
                    ScrollBar::vertical("style-picker-bar", &self.scroll.0.borrow().base_handle)
                        .always_on(),
                )
        });
        div()
            .id("style-picker-list")
            .role(gpui::accesskit::Role::List)
            .aria_label(translate(cx, "styles-styles"))
            .relative()
            .w_full()
            .h(px(height))
            .flex()
            .bg(rgba(c.field))
            .child(
                uniform_list("style-picker-rows", count, cx.processor(Self::list_rows))
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .h_full(),
            )
            .children(bar)
    }

    fn foot(&self, cx: &App) -> Option<SharedString> {
        let session = session_entity(self.shell, cx).filter(|_| self.stepping)?;
        let row = self.shown_rows(cx).into_iter().nth(self.current)?;
        let step = LineStep::of(&session, true, cx)?;
        let i18n = cx.try_global::<I18nHandle>()?.0.read(cx);
        Some(step.foot(row.name, i18n))
    }
}

impl Render for StylePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(anchor) = self.anchor else {
            return div();
        };
        let c = ControlColours::active(cx);
        let filter = self.filter(window, cx);
        let filter_focus = filter.read(cx).focus_handle(cx);
        let rows = self.shown_rows(cx).len();
        let empty = (rows == 0).then(|| {
            let any = self.rows(cx).is_empty();
            let text = translate(
                cx,
                if any {
                    "styles-no-styles"
                } else {
                    "styles-no-matching-styles"
                },
            );
            div().text_color(rgba(c.muted)).child(text)
        });
        let step = ToolButton::new(
            "style-picker-step",
            "style-apply",
            translate(cx, "styles-step-through-lines"),
        )
        .tip(translate(cx, "styles-step-through-lines-enter-applies"))
        .side(STEP_BUTTON)
        .checked(self.stepping)
        .on_click(cx.listener(|this, _, _, cx| {
            this.stepping = !this.stepping;
            cx.notify();
        }));
        let close = cx.entity().downgrade();
        let revert = close.clone();
        div().child(
            Popover::new(
                "style-picker",
                Some(anchor),
                translate(cx, "styles-choose-a-style"),
            )
            .initial_focus(&filter_focus)
            .on_keep(move |_, cx| {
                let _ = close.update(cx, Self::close);
            })
            .on_revert(move |_, cx| {
                let _ = revert.update(cx, Self::close);
            })
            .child(
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .w(px(FILTER_WIDTH))
                            .capture_key_down(cx.listener(Self::on_filter_key))
                            .child(
                                TextField::new("style-picker-filter", &filter)
                                    .aria_label(translate(cx, "styles-filter-styles")),
                            ),
                    )
                    .child(step),
            )
            .children(empty)
            .children((rows > 0).then(|| self.list(rows, cx)))
            .children(self.foot(cx).map(|foot| {
                div()
                    .w(px(FILTER_WIDTH + 4.0 + STEP_BUTTON))
                    .text_color(rgba(c.muted))
                    .child(foot)
            })),
        )
    }
}
