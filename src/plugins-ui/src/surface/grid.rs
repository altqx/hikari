use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Styled as _, Window, canvas, div, px,
};
use hikari_shell::{LocaleDirectionExt as _, program_direction};

pub(crate) struct Cell {
    pub(crate) element: AnyElement,
    pub(crate) fills: bool,
}

/// Lays cells out as Qt's `GridLayout` does: a column is as wide as its widest cell, and the
/// columns with a filling cell share the room that is left.
pub(crate) fn grid(
    id: ElementId,
    columns: usize,
    spacing: f32,
    cells: Vec<Cell>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let natural = window.use_keyed_state(id.clone(), cx, |_, _| Vec::<Vec<Pixels>>::new());
    let mut fills = vec![false; columns];
    for (index, cell) in cells.iter().enumerate() {
        fills[index % columns] |= cell.fills;
    }
    let count = cells.len();
    natural.update(cx, |rows, _| {
        rows.resize(count.div_ceil(columns), Vec::new());
        for row in rows {
            row.resize(columns, px(0.0));
        }
    });
    let widths: Vec<Pixels> = (0..columns)
        .map(|column| {
            let rows = natural.read(cx).iter();
            rows.map(|row| row[column]).fold(px(0.0), Pixels::max)
        })
        .collect();
    let dir = program_direction(cx);
    let mut table = div().id(id).w_full().flex().flex_col().gap(px(spacing));
    let mut cells = cells.into_iter().enumerate().peekable();
    while cells.peek().is_some() {
        let mut row = div()
            .w_full()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(spacing));
        for (index, cell) in cells.by_ref().take(columns) {
            let (at, column) = (index / columns, index % columns);
            let measured = natural.clone();
            let probe = canvas(
                move |bounds, _, cx| {
                    let width = bounds.size.width;
                    let known = measured.read(cx).get(at).map(|row| row[column]);
                    if known.is_some_and(|known| (known - width).abs() > px(0.5)) {
                        measured.update(cx, |rows, cx| {
                            rows[at][column] = width;
                            cx.notify();
                        });
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full();
            let slot = div().flex().flex_row_for(dir).items_center().min_w_0();
            row = row.child(if fills[column] {
                slot.flex_1()
                    .child(div().w_full().min_w_0().child(cell.element))
            } else {
                slot.flex_none().min_w(widths[column]).child(
                    div()
                        .relative()
                        .flex_none()
                        .child(cell.element)
                        .child(probe),
                )
            });
        }
        table = table.child(row);
    }
    table
}
