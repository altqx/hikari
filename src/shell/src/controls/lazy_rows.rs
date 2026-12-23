use gpui::{
    AnyElement, App, Bounds, FocusHandle, ListOffset, ListState, Pixels, RenderOnce, Window,
    canvas, div, list, prelude::*, px,
};

type RowRenderer = Box<dyn FnMut(usize, &mut Window, &mut App) -> AnyElement>;

/// The rows of a list that draws only those in view. In the scroll bar a row that wasn't drawn yet
/// counts as `height`.
#[derive(IntoElement)]
pub struct LazyRows {
    list: ListState,
    height: Pixels,
    render_row: RowRenderer,
}

impl LazyRows {
    pub fn new(
        list: &ListState,
        height: Pixels,
        render_row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            list: list.clone(),
            height,
            render_row: Box::new(render_row),
        }
    }
}

impl RenderOnce for LazyRows {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let drawn_width = window.use_keyed_state("lazy-rows-width", cx, |_, _| None);
        let (rows, height) = (self.list.clone(), self.height);
        // gpui's list forgets its height estimates on its first draw and whenever its width changes.
        let estimates = canvas(
            move |bounds, _, cx| {
                let width = Some(bounds.size.width);
                if *drawn_width.read(cx) != width {
                    drawn_width.update(cx, |drawn, _| *drawn = width);
                    expect_row_height(&rows, height);
                }
            },
            |_, _, _, _| {},
        );
        div()
            .relative()
            .size_full()
            .child(list(self.list, self.render_row).size_full())
            .child(estimates.absolute().size_full())
    }
}

/// Makes `shown`, the rows `list` draws, the same as `rows`, and keeps the view where it is. In the
/// scroll bar a row that wasn't drawn yet counts as `height`.
pub fn follow_rows<T: Clone + PartialEq>(
    list: &ListState,
    shown: &mut Vec<T>,
    rows: &[T],
    height: Pixels,
) {
    if *shown == rows {
        return;
    }
    let first = shown.iter().zip(rows).take_while(|(a, b)| a == b).count();
    let old = shown[first..].iter().rev();
    let last = old
        .zip(rows[first..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    list.splice(first..shown.len() - last, rows.len() - first - last);
    expect_row_height(list, height);
    *shown = rows.to_vec();
}

/// Lets the rows `list` hasn't drawn yet count as `height` in the scroll bar.
pub fn expect_row_height(list: &ListState, height: Pixels) {
    let _same_list = list.clone().with_uniform_item_height(height);
}

/// Scrolls as little as shows `row`, or to it when the list was never drawn.
pub fn reveal_row(list: &ListState, row: usize) {
    if list.viewport_bounds().size.height > px(0.0) {
        list.scroll_to_reveal_item(row);
    } else {
        list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.0),
        });
    }
}

/// Keeps `row` drawn while `focus` has the keyboard, also when it is scrolled out of view.
pub fn draw_while_focused(list: &ListState, row: usize, focus: FocusHandle, height: Pixels) {
    list.splice_focusable(row..row + 1, [Some(focus)]);
    expect_row_height(list, height);
}

/// Shows `row` and then calls `then` with its place in the window.
pub fn when_in_view(
    list: &ListState,
    row: usize,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static,
) {
    let view = list.viewport_bounds();
    let shown = list
        .bounds_for_item(row)
        .filter(|place| place.top() >= view.top() && place.bottom() <= view.bottom());
    if let Some(place) = shown {
        window.defer(cx, move |window, cx| then(place, window, cx));
        return;
    }
    reveal_row(list, row);
    window.refresh();
    let list = list.clone();
    // gpui runs next-frame callbacks before that frame draws, so the second one sees the row.
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            if let Some(place) = list.bounds_for_item(row) {
                then(place, window, cx);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use gpui::{ListAlignment, ListOffset, ListState, px};

    use super::follow_rows;

    #[test]
    fn rows_added_and_removed_above_leave_the_same_row_at_the_top() {
        let list = ListState::new(0, ListAlignment::Top, px(0.0));
        let mut shown = Vec::new();
        follow_rows(&list, &mut shown, &["a", "b", "c", "d"], px(20.0));
        assert_eq!(list.item_count(), 4);
        list.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(5.0),
        });
        follow_rows(
            &list,
            &mut shown,
            &["a", "a1", "a2", "b", "c", "d"],
            px(20.0),
        );
        let top = list.logical_scroll_top();
        assert_eq!((top.item_ix, top.offset_in_item), (4, px(5.0)));
        follow_rows(&list, &mut shown, &["a", "c"], px(20.0));
        assert_eq!(list.logical_scroll_top().item_ix, 1);
        assert_eq!((shown, list.item_count()), (vec!["a", "c"], 2));
    }
}
