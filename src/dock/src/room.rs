use gpui::{Axis, Context, Pixels, Size, Window, px, size};
use gpui_component::dock::{NodeId, PaneRef};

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
    Edge(Reach),
}

impl Border {
    fn reach(&self) -> Reach {
        match self {
            Self::Split {
                sizes, mins, index, ..
            } => Reach::within(sizes, mins, *index),
            Self::Edge(reach) => *reach,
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
                    Border::Edge(_) => area.set_dock_size(placement, px(extent), window, cx),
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
        let edge_axis = match placement {
            DockPlacement::Center => None,
            DockPlacement::Left | DockPlacement::Right => Some(Axis::Horizontal),
            DockPlacement::Bottom => Some(Axis::Vertical),
        };
        if let Some(axis) = edge_axis {
            let spare = area.layout(DockPlacement::Center).map_or(0.0, |tree| {
                along(middle, axis) - layout_least(tree.root(), axis, &least)
            });
            let now = along(room, axis);
            let reach = Reach {
                now,
                least: layout_least(node, axis, &least).min(now),
                most: now + spare.max(0.0),
            };
            *side(axis, &mut width, &mut height) = Some(Border::Edge(reach));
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

fn holds_node(node: &gpui_component::dock::PaneNode, target: NodeId) -> bool {
    node.id() == target
        || match node.kind() {
            PaneRef::Split { children, .. } => {
                children.iter().any(|child| holds_node(child, target))
            }
            PaneRef::Tabs { .. } => false,
        }
}

pub(crate) fn shown_sizes(stored: &[Option<Pixels>], room: f32) -> Vec<f32> {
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
