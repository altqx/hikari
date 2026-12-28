use std::rc::Rc;

use gpui::{
    Anchor, App, AppContext as _, Bounds, ElementId, Entity, FontWeight, IntoElement, MouseButton,
    Pixels, RenderOnce, ScrollHandle, SharedString, Subscription, Window, accesskit, anchored,
    deferred, div, prelude::*, px,
};
use gpui_component::input::{Enter, Escape, InputEvent, InputState, MoveDown, MoveUp};

use super::field::{ComboBox, DismissHandler, SelectHandler, TextField};
use super::quick_frame::announce;
use super::style::{CONTROL_HEIGHT, ControlColours, POPUP_RADIUS, RADIUS, over, rgba};
use super::tooltip::with_tooltip_content;

const ROWS_SHOWN: f32 = 12.0;
const LEAST_WIDTH: f32 = 220.0;
const LIST_PADDING: f32 = 4.0;
const ROW_PADDING_X: f32 = 8.0;
const GROUPED_ROW_INDENT: f32 = 18.0;
const SEARCH_MARGIN: f32 = 4.0;
const WINDOW_MARGIN: f32 = 6.0;

/// What a searchable [`ComboBox`] row has besides its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChoiceDetail {
    /// The value's internal name: search finds it, and the row's tool tip shows it.
    pub id: SharedString,
    /// The heading that rows of the same group stand under.
    pub group: Option<SharedString>,
}

/// The search field's texts, which come from the caller's own messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceSearch {
    pub placeholder: SharedString,
    pub no_matches: SharedString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Row {
    Group(SharedString),
    Choice(usize),
}

fn matching_rows(labels: &[SharedString], details: &[ChoiceDetail], query: &str) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut heading = None;
    for (index, (label, detail)) in labels.iter().zip(details).enumerate() {
        let found = [Some(label), Some(&detail.id), detail.group.as_ref()]
            .into_iter()
            .flatten()
            .any(|text| text.to_lowercase().contains(&query));
        if !found {
            continue;
        }
        if detail.group != heading {
            heading = detail.group.clone();
            rows.extend(heading.clone().map(Row::Group));
        }
        rows.push(Row::Choice(index));
    }
    rows
}

pub(super) fn matching_editable_rows(
    labels: &[SharedString],
    details: &[ChoiceDetail],
    query: &str,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut heading = None;
    for (index, (label, detail)) in labels.iter().zip(details).enumerate() {
        let found = query.is_empty()
            || label.to_lowercase().contains(&query)
            || detail.id.to_lowercase().contains(&query);
        if !found {
            continue;
        }
        if detail.group != heading {
            heading = detail.group.clone();
            rows.extend(heading.clone().map(Row::Group));
        }
        rows.push(Row::Choice(index));
    }
    rows
}

pub(super) fn contains_choice(rows: &[Row], index: usize) -> bool {
    rows.contains(&Row::Choice(index))
}

pub(super) fn row_position(rows: &[Row], index: usize) -> Option<usize> {
    rows.iter().position(|row| *row == Row::Choice(index))
}

pub(super) fn choice_after(rows: &[Row], from: Option<usize>, back: bool) -> Option<usize> {
    let choices: Vec<usize> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Choice(index) => Some(*index),
            Row::Group(_) => None,
        })
        .collect();
    let at = from.and_then(|from| choices.iter().position(|&index| index == from));
    let to = match at {
        None => 0,
        Some(at) if back => at.saturating_sub(1),
        Some(at) => (at + 1).min(choices.len() - 1),
    };
    choices.get(to).copied()
}

struct ListState {
    search: Entity<InputState>,
    highlighted: Option<usize>,
    reveal: bool,
    scroll: ScrollHandle,
    _edited: Subscription,
}

/// A [`ComboBox`]'s list with a search field and group headings, for long lists.
#[derive(IntoElement)]
pub(super) struct ChoiceList {
    pub(super) id: ElementId,
    pub(super) anchor: Bounds<Pixels>,
    pub(super) labels: Rc<[SharedString]>,
    pub(super) details: Rc<[ChoiceDetail]>,
    pub(super) search: ChoiceSearch,
    pub(super) current: Option<usize>,
    pub(super) on_select: SelectHandler,
    pub(super) on_dismiss: DismissHandler,
}

impl RenderOnce for ChoiceList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let current = self.current;
        let placeholder = self.search.placeholder.clone();
        let state = window.use_keyed_state(self.id.clone(), cx, |window, cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let edited = cx.subscribe(&search, |this: &mut ListState, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.highlighted = None;
                    this.reveal = true;
                    cx.notify();
                }
            });
            let field = search.clone();
            window.defer(cx, move |window, cx| {
                field.update(cx, |field, cx| field.focus(window, cx));
            });
            ListState {
                search,
                highlighted: current,
                reveal: true,
                scroll: ScrollHandle::new(),
                _edited: edited,
            }
        });
        let (search, chosen, scroll) = {
            let state = state.read(cx);
            (
                state.search.clone(),
                state.highlighted,
                state.scroll.clone(),
            )
        };
        let rows = matching_rows(&self.labels, &self.details, &search.read(cx).value());
        let is_shown = |index: &usize| rows.contains(&Row::Choice(*index));
        let highlighted = chosen
            .filter(is_shown)
            .or_else(|| choice_after(&rows, None, false));
        let reveal = state.update(cx, |state, _| std::mem::take(&mut state.reveal));
        if reveal
            && let Some(index) = highlighted
            && let Some(at) = rows.iter().position(|row| *row == Row::Choice(index))
        {
            scroll.scroll_to_item(at);
        }

        let pick: SelectHandler = {
            let (on_select, on_dismiss) = (self.on_select, Rc::clone(&self.on_dismiss));
            Rc::new(move |index, window, cx| {
                on_dismiss(window, cx);
                if Some(index) != current {
                    on_select(index, window, cx);
                }
            })
        };
        let highlight = move |index: Option<usize>, reveal: bool, cx: &mut App| {
            state.update(cx, |state, cx| {
                state.highlighted = index;
                state.reveal = reveal;
                cx.notify();
            });
        };

        let row_height = ComboBox::ROW_HEIGHT;
        let search_height = CONTROL_HEIGHT + 2.0 * SEARCH_MARGIN;
        let room = f32::from(window.viewport_size().height) - 2.0 * WINDOW_MARGIN - search_height;
        let height = (rows.len().max(1) as f32).min(ROWS_SHOWN) * row_height + LIST_PADDING;
        let mut list = div()
            .id(ElementId::from((self.id.clone(), "rows")))
            .role(accesskit::Role::ListBox)
            .track_scroll(&scroll)
            .h(px(height.min(room.max(row_height + LIST_PADDING))))
            .px(px(LIST_PADDING))
            .pb(px(LIST_PADDING))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if rows.is_empty() {
            list = list.child(
                div()
                    .h(px(row_height))
                    .px(px(ROW_PADDING_X))
                    .flex()
                    .items_center()
                    .text_color(rgba(c.muted))
                    .child(self.search.no_matches),
            );
        }
        for row in &rows {
            let line = div()
                .flex_shrink_0()
                .h(px(row_height))
                .px(px(ROW_PADDING_X))
                .flex()
                .items_center()
                .whitespace_nowrap();
            let index = match row {
                Row::Group(title) => {
                    let title = line
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(c.muted))
                        .child(title.clone());
                    list = list.child(title);
                    continue;
                }
                Row::Choice(index) => *index,
            };
            let label = self.labels[index].clone();
            let detail = &self.details[index];
            let (hover, row_pick) = (highlight.clone(), Rc::clone(&pick));
            let mut line = line
                .id(ElementId::from((self.id.clone(), format!("row-{index}"))))
                .role(accesskit::Role::ListBoxOption)
                .aria_label(label.clone())
                .aria_selected(Some(index) == current)
                .rounded(px(RADIUS))
                .when(detail.group.is_some(), |line| {
                    line.pl(px(GROUPED_ROW_INDENT))
                })
                .on_hover(move |hovered: &bool, _, cx| {
                    if *hovered {
                        hover(Some(index), false, cx);
                    }
                })
                .on_click(move |_, window, cx| row_pick(index, window, cx));
            if Some(index) == current {
                line = line.font_weight(FontWeight::SEMIBOLD);
            }
            if Some(index) == highlighted {
                let pressed = over(c.pressed, Some(c.select));
                line = line
                    .bg(rgba(c.select))
                    .when(c.high_contrast, |s| {
                        s.border_1().border_color(rgba(c.accent))
                    })
                    .active(move |s| s.bg(rgba(pressed)));
            }
            if detail.id != label {
                let id = detail.id.clone();
                line = with_tooltip_content(line, move |cx| {
                    let muted = ControlColours::active(cx).muted;
                    div()
                        .text_color(rgba(muted))
                        .child(id.clone())
                        .into_any_element()
                });
            }
            list = list.child(line.child(label));
        }

        let above = choice_after(&rows, highlighted, true);
        let below = choice_after(&rows, highlighted, false);
        let reach = {
            let labels = self.labels.clone();
            move |index: Option<usize>, cx: &mut App| {
                highlight(index, true, cx);
                if let Some(label) = index.and_then(|index| labels.get(index)) {
                    announce(label.clone(), false, cx);
                }
            }
        };
        let (up, down) = (reach.clone(), reach);
        let (escape, outside) = (Rc::clone(&self.on_dismiss), self.on_dismiss);
        let field_id = ElementId::from((self.id.clone(), "search"));
        let popup = div()
            .id(self.id)
            .occlude()
            .w(self.anchor.size.width.max(px(LEAST_WIDTH)))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(c.popup_border()))
            .rounded(px(POPUP_RADIUS))
            .shadow(c.popup_shadow())
            .text_color(rgba(c.text))
            .flex()
            .flex_col()
            .capture_action(move |_: &MoveUp, _, cx| {
                up(above, cx);
                cx.stop_propagation();
            })
            .capture_action(move |_: &MoveDown, _, cx| {
                down(below, cx);
                cx.stop_propagation();
            })
            .capture_action(move |_: &Enter, window, cx| {
                if let Some(index) = highlighted {
                    pick(index, window, cx);
                }
                cx.stop_propagation();
            })
            .capture_action(move |_: &Escape, window, cx| {
                escape(window, cx);
                cx.stop_propagation();
            })
            .on_mouse_down_out(move |_, window, cx| outside(window, cx))
            .child(
                div()
                    .p(px(SEARCH_MARGIN))
                    .child(TextField::new(field_id, &search).aria_label(self.search.placeholder)),
            )
            .child(list);
        deferred(
            anchored()
                .attach(self.anchor, Anchor::TopLeft)
                .anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(px(WINDOW_MARGIN))
                .child(popup),
        )
        .with_priority(1)
    }
}

pub(super) type HoverHandler = Rc<dyn Fn(usize, &mut App)>;

/// Non-focus-stealing filtered popup for a searchable [`super::field::EditableComboBox`].
#[derive(IntoElement)]
pub(super) struct FilteredChoiceList {
    pub(super) id: ElementId,
    pub(super) anchor: Bounds<Pixels>,
    pub(super) labels: Rc<[SharedString]>,
    pub(super) details: Rc<[ChoiceDetail]>,
    pub(super) rows: Vec<Row>,
    pub(super) no_matches: SharedString,
    pub(super) current: Option<usize>,
    pub(super) highlighted: Option<usize>,
    pub(super) scroll: ScrollHandle,
    pub(super) on_hover: HoverHandler,
    pub(super) on_select: SelectHandler,
    pub(super) on_dismiss: DismissHandler,
}

impl RenderOnce for FilteredChoiceList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let row_height = ComboBox::ROW_HEIGHT;
        let room = f32::from(window.viewport_size().height) - 2.0 * WINDOW_MARGIN;
        let height =
            (self.rows.len().max(1) as f32).min(ROWS_SHOWN) * row_height + 2.0 * LIST_PADDING;
        let mut list = div()
            .id(ElementId::from((self.id.clone(), "rows")))
            .role(accesskit::Role::ListBox)
            .track_scroll(&self.scroll)
            .h(px(height.min(room.max(row_height + 2.0 * LIST_PADDING))))
            .p(px(LIST_PADDING))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if self.rows.is_empty() {
            list = list.child(
                div()
                    .h(px(row_height))
                    .px(px(ROW_PADDING_X))
                    .flex()
                    .items_center()
                    .text_color(rgba(c.muted))
                    .child(self.no_matches),
            );
        }
        for row in &self.rows {
            let line = div()
                .flex_shrink_0()
                .h(px(row_height))
                .px(px(ROW_PADDING_X))
                .flex()
                .items_center()
                .whitespace_nowrap();
            let index = match row {
                Row::Group(title) => {
                    let title = line
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(c.muted))
                        .child(title.clone());
                    list = list.child(title);
                    continue;
                }
                Row::Choice(index) => *index,
            };
            let label = self.labels[index].clone();
            let detail = &self.details[index];
            let hover = Rc::clone(&self.on_hover);
            let pick = Rc::clone(&self.on_select);
            let mut line = line
                .id(ElementId::from((self.id.clone(), format!("row-{index}"))))
                .role(accesskit::Role::ListBoxOption)
                .aria_label(label.clone())
                .aria_selected(Some(index) == self.current)
                .rounded(px(RADIUS))
                .when(detail.group.is_some(), |line| {
                    line.pl(px(GROUPED_ROW_INDENT))
                })
                .on_hover(move |hovered: &bool, _, cx| {
                    if *hovered {
                        hover(index, cx);
                    }
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    pick(index, window, cx);
                });
            if Some(index) == self.current {
                line = line.font_weight(FontWeight::SEMIBOLD);
            }
            if Some(index) == self.highlighted {
                let pressed = over(c.pressed, Some(c.select));
                line = line
                    .bg(rgba(c.select))
                    .when(c.high_contrast, |s| {
                        s.border_1().border_color(rgba(c.accent))
                    })
                    .active(move |s| s.bg(rgba(pressed)));
            }
            if !detail.id.is_empty() && detail.id != label {
                let id = detail.id.clone();
                line = with_tooltip_content(line, move |cx| {
                    let muted = ControlColours::active(cx).muted;
                    div()
                        .text_color(rgba(muted))
                        .child(id.clone())
                        .into_any_element()
                });
            }
            list = list.child(line.child(label));
        }

        let anchor = self.anchor;
        let outside = self.on_dismiss;
        let popup = div()
            .id(self.id)
            .occlude()
            .w(self.anchor.size.width.max(px(LEAST_WIDTH)))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(c.popup_border()))
            .rounded(px(POPUP_RADIUS))
            .shadow(c.popup_shadow())
            .text_color(rgba(c.text))
            .flex()
            .flex_col()
            .on_mouse_down_out(move |event, window, cx| {
                if !anchor.contains(&event.position) {
                    outside(window, cx);
                }
            })
            .child(list);
        deferred(
            anchored()
                .attach(self.anchor, Anchor::BottomLeft)
                .anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(px(WINDOW_MARGIN))
                .child(popup),
        )
        .with_priority(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_names_ids_and_groups_and_the_keys_skip_headings() {
        let row = |id: &'static str, group: &'static str| ChoiceDetail {
            id: id.into(),
            group: Some(group.into()),
        };
        let labels = ["Font size", "Blur", "Outline"].map(SharedString::from);
        let details = [
            row("fs", "Font"),
            row("blur", "Border"),
            row("bord", "Border"),
        ];
        let group = |title: &'static str| Row::Group(title.into());

        let all = matching_rows(&labels, &details, "");
        assert_eq!(
            all,
            [
                group("Font"),
                Row::Choice(0),
                group("Border"),
                Row::Choice(1),
                Row::Choice(2)
            ]
        );
        assert_eq!(choice_after(&all, Some(0), false), Some(1));
        assert_eq!(choice_after(&all, Some(1), true), Some(0));
        assert_eq!(choice_after(&all, Some(2), false), Some(2));

        for (query, found) in [("FS ", vec![0]), ("bord", vec![1, 2]), ("line", vec![2])] {
            let rows = matching_rows(&labels, &details, query);
            let choices: Vec<_> = rows
                .iter()
                .filter_map(|row| match row {
                    Row::Choice(index) => Some(*index),
                    Row::Group(_) => None,
                })
                .collect();
            assert_eq!(choices, found, "{query}");
        }
        let none = matching_rows(&labels, &details, "zz");
        assert_eq!((none.len(), choice_after(&none, None, false)), (0, None));

        let editable_group = matching_editable_rows(&labels, &details, "Border");
        assert!(editable_group.is_empty());
        let editable_id = matching_editable_rows(&labels, &details, "bord");
        assert_eq!(editable_id, [group("Border"), Row::Choice(2)]);
    }
}
