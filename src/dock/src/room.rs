use gpui::{Axis, Bounds, Context, Pixels, Size, Window, px, size};
use gpui_component::dock::{NodeId, PaneNode, PaneRef};

use crate::panel::{DockPlacement, find_panel_placement};
use crate::workspace::{DockWorkspace, along, layout_least, middle_bounds, scaled_to};

/// How far one side of a docked panel can be resized before a panel gets smaller than its least
/// size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub now: f32,
    pub least: f32,
    pub most: f32,
}

impl Reach {
    fn within(sizes: &[f32], mins: &[f32], index: usize) -> Self {
        let spare: f32 = sizes
            .iter()
            .zip(mins)
            .enumerate()
            .filter(|&(at, _)| at != index)
            .map(|(_, (size, min))| (size - min).max(0.0))
            .sum();
        Self {
            now: sizes[index],
            least: mins[index].min(sizes[index]),
            most: sizes[index] + spare,
        }
    }
}

/// A docked panel's size, and its reach along each side that a split or an edge dock can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelRoom {
    pub size: Size<Pixels>,
    pub width: Option<Reach>,
    pub height: Option<Reach>,
}

enum Border {
    Split {
        node: NodeId,
        sizes: Vec<f32>,
        mins: Vec<f32>,
        index: usize,
    },
    /// The border of an open edge dock: the panel's own, or one next to the middle it is in.
    Dock {
        edge: DockPlacement,
        size: f32,
        reach: Reach,
    },
}

impl Border {
    fn reach(&self) -> Reach {
        match self {
            Self::Split {
                sizes, mins, index, ..
            } => Reach::within(sizes, mins, *index),
            Self::Dock { reach, .. } => *reach,
        }
    }
}

struct Docked {
    placement: DockPlacement,
    size: Size<Pixels>,
    width: Option<Border>,
    height: Option<Border>,
}

impl DockWorkspace {
    /// How `panel_name` can be resized where it is docked. `None` when it isn't docked or the dock
    /// hasn't been drawn yet.
    pub fn panel_room(&self, panel_name: &str, cx: &gpui::App) -> Option<PanelRoom> {
        let docked = self.docked(panel_name, cx)?;
        Some(PanelRoom {
            size: docked.size,
            width: docked.width.as_ref().map(Border::reach),
            height: docked.height.as_ref().map(Border::reach),
        })
    }

    /// Resizes docked `panel_name` towards `wanted`, as far as [`Self::panel_room`] allows.
    pub fn resize_docked_panel(
        &mut self,
        panel_name: &str,
        wanted: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(docked) = self.docked(panel_name, cx) else {
            return false;
        };
        let placement = docked.placement;
        let mut resized = false;
        for (axis, border) in [
            (Axis::Horizontal, docked.width),
            (Axis::Vertical, docked.height),
        ] {
            let Some(border) = border else { continue };
            let reach = border.reach();
            let extent = along(wanted, axis).clamp(reach.least, reach.most);
            if (extent - reach.now).abs() < 0.5 {
                continue;
            }
            resized = true;
            self.dock_area()
                .clone()
                .update(cx, |area, cx| match border {
                    Border::Split {
                        node,
                        sizes,
                        mins,
                        index,
                    } => {
                        let sizes = resized_slot(&sizes, &mins, index, extent);
                        let sizes = sizes.into_iter().map(px).collect();
                        area.set_split_sizes(node, sizes, window, cx);
                    }
                    Border::Dock { edge, size, reach } => {
                        let grown = extent - reach.now;
                        let size = if edge == placement {
                            size + grown
                        } else {
                            size - grown
                        };
                        area.set_dock_size(edge, px(size), window, cx);
                    }
                });
        }
        if resized {
            cx.notify();
        }
        resized
    }

    fn docked(&self, panel_name: &str, cx: &gpui::App) -> Option<Docked> {
        let panel = self.catalog().get(panel_name)?.panel_id(cx);
        let area = self.dock_area().read(cx);
        let placement = find_panel_placement(area, panel)?;
        let least = self.panel_least_sizes(cx);
        let whole = area.bounds().size;
        if whole.width <= px(0.0) || whole.height <= px(0.0) {
            return None;
        }
        let middle = middle_bounds(area).size;
        let edge = || {
            area.dock_size(placement)
                .filter(|_| area.is_dock_open(placement))
        };
        let mut room = match placement {
            DockPlacement::Center => middle,
            DockPlacement::Left | DockPlacement::Right => size(edge()?, whole.height),
            DockPlacement::Bottom => size(middle.width, edge()?),
        };

        let tree = area.layout(placement)?;
        let target = tree.find_panel_node(panel)?;
        let mut node = tree.root();
        let (mut width, mut height) = (None, None);
        let own_least = |axis| layout_least(node, axis, &least);
        let across = |edge, axis| {
            let size = f32::from(area.dock_size(edge).filter(|_| area.is_dock_open(edge))?);
            let (now, beside, beside_at) = if edge == placement {
                (size, along(middle, axis), DockPlacement::Center)
            } else {
                (along(middle, axis), size, edge)
            };
            let beside_least = layout_least(area.layout(beside_at)?.root(), axis, &least);
            let reach = Reach {
                now,
                least: own_least(axis).min(now),
                most: now + (beside - beside_least).max(0.0),
            };
            Some(Border::Dock { edge, size, reach })
        };
        match placement {
            DockPlacement::Center if only_group(node) == Some(target) => {
                width = across(DockPlacement::Right, Axis::Horizontal)
                    .or_else(|| across(DockPlacement::Left, Axis::Horizontal));
                height = across(DockPlacement::Bottom, Axis::Vertical);
            }
            DockPlacement::Center => {}
            DockPlacement::Left | DockPlacement::Right => {
                width = across(placement, Axis::Horizontal);
            }
            DockPlacement::Bottom => height = across(placement, Axis::Vertical),
        }
        while node.id() != target {
            let PaneRef::Split {
                axis,
                children,
                sizes,
            } = node.kind()
            else {
                return None;
            };
            let index = children
                .iter()
                .position(|child| holds_node(child, target))?;
            let sizes = shown_sizes(sizes, along(room, axis));
            let extent = px(sizes[index]);
            match axis {
                Axis::Horizontal => room.width = extent,
                Axis::Vertical => room.height = extent,
            }
            if children.len() > 1 {
                let mins = children
                    .iter()
                    .map(|child| layout_least(child, axis, &least))
                    .collect();
                *side(axis, &mut width, &mut height) = Some(Border::Split {
                    node: node.id(),
                    sizes,
                    mins,
                    index,
                });
            }
            node = &children[index];
        }
        Some(Docked {
            placement,
            size: room,
            width,
            height,
        })
    }
}

fn side<'a, T>(axis: Axis, width: &'a mut T, height: &'a mut T) -> &'a mut T {
    match axis {
        Axis::Horizontal => width,
        Axis::Vertical => height,
    }
}

fn only_group(node: &gpui_component::dock::PaneNode) -> Option<NodeId> {
    match node.kind() {
        PaneRef::Tabs { .. } => Some(node.id()),
        PaneRef::Split { children, .. } => match children {
            [child] => only_group(child),
            _ => None,
        },
    }
}

fn holds_node(node: &gpui_component::dock::PaneNode, target: NodeId) -> bool {
    node.id() == target
        || match node.kind() {
            PaneRef::Split { children, .. } => {
                children.iter().any(|child| holds_node(child, target))
            }
            PaneRef::Tabs { .. } => false,
        }
}

/// Where `target` lies when `node` fills `room`.
pub(crate) fn node_rect(
    node: &PaneNode,
    target: NodeId,
    room: Bounds<Pixels>,
) -> Option<Bounds<Pixels>> {
    if node.id() == target {
        return Some(room);
    }
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        return None;
    };
    let extents = shown_sizes(sizes, along(room.size, axis));
    let mut part = room;
    for (child, extent) in children.iter().zip(extents) {
        match axis {
            Axis::Horizontal => part.size.width = px(extent),
            Axis::Vertical => part.size.height = px(extent),
        }
        if let Some(found) = node_rect(child, target, part) {
            return Some(found);
        }
        match axis {
            Axis::Horizontal => part.origin.x += px(extent),
            Axis::Vertical => part.origin.y += px(extent),
        }
    }
    None
}

/// The sizes a split's children are drawn with when it has `room`.
pub fn shown_sizes(stored: &[Option<Pixels>], room: f32) -> Vec<f32> {
    let known: f32 = stored.iter().flatten().copied().map(f32::from).sum();
    let open = stored.iter().filter(|size| size.is_none()).count();
    let share = (room - known).max(0.0) / open.max(1) as f32;
    let sizes: Vec<f32> = stored
        .iter()
        .map(|size| size.map_or(share, f32::from))
        .collect();
    scaled_to(&sizes, room)
}

fn resized_slot(sizes: &[f32], mins: &[f32], index: usize, extent: f32) -> Vec<f32> {
    let mut next = sizes.to_vec();
    let mut need = extent - sizes[index];
    next[index] = extent;
    if need < 0.0 {
        let neighbour = if index + 1 < sizes.len() {
            index + 1
        } else {
            index - 1
        };
        next[neighbour] -= need;
        return next;
    }
    for distance in 1..sizes.len() {
        for donor in [Some(index + distance), index.checked_sub(distance)]
            .into_iter()
            .flatten()
            .filter(|&donor| donor < sizes.len())
        {
            let take = (next[donor] - mins[donor]).max(0.0).min(need);
            next[donor] -= take;
            need -= take;
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_grows_only_into_its_siblings_spare_room() {
        let (sizes, mins) = ([300.0, 400.0, 200.0], [100.0, 350.0, 150.0]);
        let reach = Reach::within(&sizes, &mins, 0);
        assert_eq!((reach.least, reach.most), (100.0, 400.0));
        for (index, extent, expected) in [
            (0, 400.0, [400.0, 350.0, 150.0]),
            (0, 200.0, [200.0, 500.0, 200.0]),
            (2, 350.0, [200.0, 350.0, 350.0]),
            (2, 150.0, [300.0, 450.0, 150.0]),
        ] {
            assert_eq!(resized_slot(&sizes, &mins, index, extent), expected);
        }
    }
}
