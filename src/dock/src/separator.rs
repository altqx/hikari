use std::collections::HashMap;

use gpui::{
    Along as _, App, AppContext as _, Axis, Bounds, CursorStyle, DragMoveEvent, EmptyView, Entity,
    EntityId, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point,
    Size, StatefulInteractiveElement as _, Styled as _, div, point, px, size,
};
use gpui_component::dock::{NodeId, PaneNode, PaneRef, PanelId};

use crate::panel::{DockArea, DockPlacement};
use crate::workspace::{SPLIT_HANDLE_WIDTH, layout_least, middle_bounds, scaled_to};

/// How far from a border the pointer still takes hold of it.
const REACH: Pixels = px(5.0);

/// The line between two neighbours of a split.
#[derive(Clone)]
struct Border {
    split: NodeId,
    index: usize,
    axis: Axis,
    line: Bounds<Pixels>,
    sizes: Vec<f32>,
    least: Vec<f32>,
}

impl Border {
    fn reach(&self) -> Bounds<Pixels> {
        self.line.dilate(REACH)
    }

    /// The split's sizes with the border moved `by`. The nearest neighbours give their room first,
    /// each down to its least size.
    fn moved(&self, by: f32) -> Vec<f32> {
        let mut sizes = self.sizes.clone();
        let (grows, gives): (usize, Vec<usize>) = if by > 0.0 {
            (self.index, (self.index + 1..sizes.len()).collect())
        } else {
            (self.index + 1, (0..=self.index).rev().collect())
        };
        let mut wanted = by.abs();
        for ix in gives {
            let room = (sizes[ix] - self.least[ix]).max(0.0).min(wanted);
            sizes[ix] -= room;
            sizes[grows] += room;
            wanted -= room;
        }
        sizes
    }

    fn evened_out(&self) -> Vec<f32> {
        self.moved((self.sizes[self.index + 1] - self.sizes[self.index]) / 2.0)
    }
}

fn borders(
    node: &PaneNode,
    place: Bounds<Pixels>,
    least: &HashMap<PanelId, Size<Pixels>>,
    found: &mut Vec<Border>,
) {
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        return;
    };
    let stored: Option<Vec<f32>> = sizes.iter().map(|size| size.map(f32::from)).collect();
    let Some(stored) = stored else {
        return;
    };
    let sizes = scaled_to(&stored, f32::from(place.size.along(axis)));
    let least_sizes: Vec<f32> = children
        .iter()
        .map(|child| layout_least(child, axis, least))
        .collect();
    let mut slot = place;
    for (index, child) in children.iter().enumerate() {
        slot.size = place.size.apply_along(axis, |_| px(sizes[index]));
        borders(child, slot, least, found);
        slot.origin = slot
            .origin
            .apply_along(axis, |start| start + px(sizes[index]));
        if index + 1 < children.len() {
            found.push(Border {
                split: node.id(),
                index,
                axis,
                line: Bounds::new(
                    slot.origin,
                    place.size.apply_along(axis, |_| px(SPLIT_HANDLE_WIDTH)),
                ),
                sizes: sizes.clone(),
                least: least_sizes.clone(),
            });
        }
    }
}

/// Where borders of both directions meet, with every border that reaches there.
fn crossings(borders: &[Border]) -> Vec<(Point<Pixels>, Vec<Border>)> {
    let along = |axis| borders.iter().filter(move |border| border.axis == axis);
    along(Axis::Horizontal)
        .flat_map(|upright| along(Axis::Vertical).map(move |level| (upright, level)))
        .filter(|(upright, level)| upright.reach().intersects(&level.reach()))
        .map(|(upright, level)| {
            let at = point(upright.line.origin.x, level.line.origin.y);
            let reaching = borders.iter().filter(|border| border.reach().contains(&at));
            (at, reaching.cloned().collect())
        })
        .collect()
}

struct CrossingDrag {
    area: EntityId,
    at: Point<Pixels>,
    borders: Vec<Border>,
}

fn set_sizes(
    area: &Entity<DockArea>,
    sizes: Vec<(NodeId, Vec<f32>)>,
    window: &mut gpui::Window,
    cx: &mut App,
) {
    area.update(cx, |area, cx| {
        for (split, sizes) in sizes {
            area.set_split_sizes(split, sizes.into_iter().map(px).collect(), window, cx);
        }
    });
}

/// Lies over `area`: dragging where borders cross moves them all, and a double-click on a border
/// makes its two neighbours equally large.
pub(crate) fn border_layer(
    area: &Entity<DockArea>,
    least: &HashMap<PanelId, Size<Pixels>>,
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    let dock = area.read(cx);
    let tree = dock
        .layout(DockPlacement::Center)
        .filter(|_| !dock.is_zoomed())?;
    let mut found = Vec::new();
    borders(tree.root(), middle_bounds(dock), least, &mut found);
    let corner = dock.bounds().origin;
    let covering = |at: Bounds<Pixels>| {
        let at = at - corner;
        div()
            .absolute()
            .left(at.origin.x)
            .top(at.origin.y)
            .w(at.size.width)
            .h(at.size.height)
    };

    let crossings = crossings(&found);
    let lines = found.into_iter().enumerate().map(|(ix, border)| {
        let area = area.clone();
        covering(border.reach())
            .id(("hikari-border", ix))
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                if event.click_count == 2 {
                    cx.stop_propagation();
                    set_sizes(&area, vec![(border.split, border.evened_out())], window, cx);
                }
            })
    });
    let handles = crossings
        .into_iter()
        .enumerate()
        .map(|(ix, (at, borders))| {
            let drag = CrossingDrag {
                area: area.entity_id(),
                at,
                borders,
            };
            covering(Bounds::new(at, size(px(0.0), px(0.0))).dilate(REACH))
                .id(("hikari-border-crossing", ix))
                .occlude()
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .on_drag(drag, |_, _, _, cx| cx.new(|_| EmptyView))
        });
    let moved_area = area.clone();
    Some(
        div()
            .absolute()
            .size_full()
            .children(lines)
            .children(handles)
            .on_drag_move(move |moved: &DragMoveEvent<CrossingDrag>, window, cx| {
                let drag = moved.drag(cx);
                if drag.area != moved_area.entity_id() {
                    return;
                }
                let by = moved.event.position - drag.at;
                let sizes = drag
                    .borders
                    .iter()
                    .map(|border| (border.split, border.moved(by.along(border.axis).into())))
                    .collect();
                cx.set_active_drag_cursor_style(CursorStyle::ResizeUpLeftDownRight, window);
                set_sizes(&moved_area, sizes, window, cx);
            }),
    )
}
