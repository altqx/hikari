use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, accesskit, div, prelude::FluentBuilder as _, px, uniform_list,
};
use hikari_shell::controls::{ControlColours, ScrollBar, icon_element, rgba, with_opacity};
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _, program_direction};
use serde_json::Value;

use super::values::{flag, items, text};

pub(crate) const ROW_HEIGHT: f32 = 28.0;
const MAX_NATURAL_HEIGHT: f32 = 240.0;
const INDENT: f32 = 16.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) id: SharedString,
    text: SharedString,
    detail: SharedString,
    icon: SharedString,
    muted: bool,
    depth: usize,
    /// Whether the row is open, when it has rows of its own.
    open: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListEvent {
    Select,
    Activate,
}

/// What a `list` or `tree` keeps between two trees of the plugin.
pub(crate) struct ListState {
    pub(crate) focus: FocusHandle,
    scroll: UniformListScrollHandle,
    opened: HashMap<String, bool>,
    current: Option<SharedString>,
    rows: Option<Rc<[Row]>>,
}

fn flatten(
    rows: &[Value],
    nested: bool,
    depth: usize,
    opened: &HashMap<String, bool>,
    out: &mut Vec<Row>,
) {
    for row in rows {
        let shared = |key| SharedString::from(text(row, key).to_owned());
        let children = if nested { items(row, "children") } else { &[] };
        let id = text(row, "id");
        let open = (!children.is_empty()).then(|| {
            let kept = opened.get(id).copied();
            kept.unwrap_or_else(|| flag(row, "expanded"))
        });
        out.push(Row {
            id: shared("id"),
            text: shared("text"),
            detail: shared("detail"),
            icon: shared("icon"),
            muted: flag(row, "muted"),
            depth,
            open,
        });
        if open == Some(true) {
            flatten(children, nested, depth + 1, opened, out);
        }
    }
}

impl ListState {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            opened: HashMap::new(),
            current: None,
            rows: None,
        }
    }

    pub(crate) fn tree_changed(&mut self, node: &Value) {
        self.rows = None;
        if !text(node, "selected").is_empty() {
            self.current = None;
        }
    }

    pub(crate) fn rows(&mut self, node: &Value) -> Rc<[Row]> {
        let opened = &self.opened;
        let rows = self.rows.get_or_insert_with(|| {
            let mut out = Vec::new();
            let nested = text(node, "kind") == "tree";
            flatten(items(node, "rows"), nested, 0, opened, &mut out);
            out.into()
        });
        Rc::clone(rows)
    }

    fn current(&self, node: &Value, rows: &[Row]) -> Option<usize> {
        let at = |id: &str| rows.iter().position(|row| row.id.as_ref() == id);
        let kept = self.current.as_deref().and_then(at);
        kept.or_else(|| at(text(node, "selected")))
    }

    pub(crate) fn choose(&mut self, id: &SharedString) {
        self.current = Some(id.clone());
    }

    pub(crate) fn toggle(&mut self, id: &str, open: bool) {
        self.opened.insert(id.to_owned(), open);
        self.rows = None;
    }

    /// The event a key on the list sends, as qt-final's list answers keys.
    pub(crate) fn key(&mut self, key: &str, node: &Value) -> Option<(ListEvent, SharedString)> {
        let rows = self.rows(node);
        let current = self.current(node, &rows);
        let next = match key {
            "up" => current.unwrap_or_default().saturating_sub(1),
            "down" => current.map_or(0, |i| i + 1).min(rows.len().checked_sub(1)?),
            _ => {
                let row = rows.get(current?)?;
                return match key {
                    "enter" => Some((ListEvent::Activate, row.id.clone())),
                    "left" | "right" if row.open.is_some() => {
                        self.toggle(&row.id, key == "right");
                        None
                    }
                    _ => None,
                };
            }
        };
        let id = rows.get(next)?.id.clone();
        self.scroll.scroll_to_item(next, ScrollStrategy::Top);
        self.choose(&id);
        Some((ListEvent::Select, id))
    }
}

type SendRow = Rc<dyn Fn(ListEvent, &SharedString, &mut App)>;
type ToggleRow = Rc<dyn Fn(&SharedString, bool, &mut App)>;
type PressKey = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;

pub(crate) struct ListHandlers {
    pub(crate) send: SendRow,
    pub(crate) toggle: ToggleRow,
    pub(crate) key: PressKey,
}

fn row_element(
    row: &Row,
    index: usize,
    nested: bool,
    selected: bool,
    handlers: Option<&(Rc<ListHandlers>, FocusHandle)>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let c = ControlColours::active(cx);
    let label = if row.detail.is_empty() {
        row.text.clone()
    } else {
        format!("{}, {}", row.text, row.detail).into()
    };
    let hover = rgba(with_opacity(c.raised, 0.6));
    let dir = program_direction(cx);
    let indent = px(6.0 + row.depth as f32 * INDENT);
    let ink = if row.muted { c.muted } else { c.text };
    let mut element = div()
        .id(index)
        .role(if nested {
            accesskit::Role::TreeItem
        } else {
            accesskit::Role::ListBoxOption
        })
        .aria_label(label)
        .aria_selected(selected)
        .relative()
        .w_full()
        .h(px(ROW_HEIGHT))
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(6.0))
        .map(|element| match dir {
            LayoutDirection::Ltr => element.pl(indent).pr(px(6.0)),
            LayoutDirection::Rtl => element.pr(indent).pl(px(6.0)),
        });
    if selected && handlers.is_some_and(|(_, list)| list.is_focused(window)) {
        element = element.aria_active_descendant();
    }
    element = if selected {
        element.bg(rgba(c.select)).child(
            div()
                .absolute()
                .map(|mark| match dir {
                    LayoutDirection::Ltr => mark.left_0(),
                    LayoutDirection::Rtl => mark.right_0(),
                })
                .top_0()
                .h_full()
                .w(px(3.0))
                .bg(rgba(c.accent)),
        )
    } else {
        element.hover(move |s| s.bg(hover))
    };
    if nested {
        let arrow = row.open.and_then(|open| {
            let role = if open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            icon_element(role, 12.0, c.text, handlers.is_none(), window, cx)
        });
        let mut slot = div()
            .id("arrow")
            .flex_none()
            .size(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .children(arrow);
        if let (Some(open), Some((handlers, _))) = (row.open, handlers) {
            let (toggle, id) = (Rc::clone(&handlers.toggle), row.id.clone());
            slot = slot.on_click(move |_, _, cx| {
                toggle(&id, !open, cx);
                cx.stop_propagation();
            });
        }
        element = element.child(slot);
    }
    if !row.icon.is_empty() {
        element = element.children(icon_element(
            &row.icon,
            16.0,
            c.text,
            handlers.is_none(),
            window,
            cx,
        ));
    }
    element = element
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgba(ink))
                .child(row.text.clone()),
        )
        .when(!row.detail.is_empty(), |element| {
            element.child(
                div()
                    .flex_none()
                    .text_color(rgba(c.muted))
                    .child(row.detail.clone()),
            )
        });
    if let Some((handlers, focus)) = handlers {
        let (send, id, focus) = (Rc::clone(&handlers.send), row.id.clone(), focus.clone());
        element = element.on_click(move |event, window, cx| {
            window.focus(&focus, cx);
            send(ListEvent::Select, &id, cx);
            if event.click_count() == 2 {
                send(ListEvent::Activate, &id, cx);
            }
        });
    }
    element.into_any_element()
}

pub(crate) struct ListLook {
    pub(crate) id: SharedString,
    pub(crate) label: SharedString,
    pub(crate) fixed_height: f32,
    pub(crate) fills: bool,
    pub(crate) enabled: bool,
}

pub(crate) fn list_widget(
    look: ListLook,
    node: &Value,
    state: &mut ListState,
    handlers: ListHandlers,
    cx: &App,
) -> AnyElement {
    let c = ControlColours::active(cx);
    let nested = text(node, "kind") == "tree";
    let rows = state.rows(node);
    let selected = SharedString::from(text(node, "selected").to_owned());
    let natural = (rows.len() as f32 * ROW_HEIGHT).clamp(2.0 * ROW_HEIGHT, MAX_NATURAL_HEIGHT);
    let height = if look.fixed_height > 0.0 {
        look.fixed_height
    } else {
        natural + 2.0
    };
    let handlers = Rc::new(handlers);
    let key = Rc::clone(&handlers.key);
    let row_handlers = look.enabled.then(|| (handlers, state.focus.clone()));
    let count = rows.len();
    let list = uniform_list("rows", count, move |range, window, cx| {
        range
            .map(|index| {
                let row = &rows[index];
                row_element(
                    row,
                    index,
                    nested,
                    !selected.is_empty() && row.id == selected,
                    row_handlers.as_ref(),
                    window,
                    cx,
                )
            })
            .collect::<Vec<_>>()
    })
    .track_scroll(&state.scroll)
    .size_full();
    let bar = state.scroll.0.borrow().base_handle.clone();
    let mut frame = div()
        .id(look.id)
        .role(if nested {
            accesskit::Role::Tree
        } else {
            accesskit::Role::ListBox
        })
        .aria_label(look.label)
        .relative()
        .w_full()
        .min_w(px(200.0))
        .bg(rgba(c.field))
        .border_1()
        .border_color(rgba(c.line))
        .child(list)
        .child(ScrollBar::vertical("bar", &bar));
    frame = if look.fills {
        frame.flex_1().min_h(px(height))
    } else {
        frame.flex_none().h(px(height))
    };
    if look.enabled {
        frame = frame
            .track_focus(&state.focus.clone().tab_stop(true))
            .on_key_down(move |event, window, cx| key(event, window, cx));
    }
    frame.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use serde_json::json;

    #[gpui::test]
    fn the_keys_walk_and_open_a_tree(cx: &mut TestAppContext) {
        let node = json!({"kind": "tree", "id": "t", "selected": "a", "rows": [
            {"id": "a", "text": "A", "children": [{"id": "a1", "text": "A1"}]},
            {"id": "b", "text": "B"},
        ]});
        let mut list = cx.update(|cx| ListState::new(cx));
        let select = |id: &'static str| Some((ListEvent::Select, SharedString::from(id)));
        assert_eq!(list.key("down", &node), select("b"));
        assert_eq!(list.key("down", &node), select("b"));
        assert_eq!(list.key("up", &node), select("a"));
        assert_eq!(list.key("right", &node), None);
        assert_eq!(list.key("down", &node), select("a1"));
        assert_eq!(
            list.key("enter", &node),
            Some((ListEvent::Activate, "a1".into()))
        );
        list.tree_changed(&node);
        assert_eq!(list.rows(&node).len(), 3);
    }
}
