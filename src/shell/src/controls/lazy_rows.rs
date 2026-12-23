use gpui::{ListOffset, ListState, Pixels, px};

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
