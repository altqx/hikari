use gpui::{App, Global, Pixels, px};
use gpui_component::dock::{DockArea, DockPlacement, NodeId, PaneNode, PaneRef, PanelId};

const SPLIT_HANDLE_WIDTH: f32 = 1.0;

struct SpaceSharing(fn(&str) -> &'static [&'static str]);

impl Global for SpaceSharing {}

/// Sets which panels a panel shares its space with: when it leaves the dock, a neighbour among
/// them takes all of its space. Without one, the two neighbours take half each.
pub fn set_space_sharing(shares_with: fn(&str) -> &'static [&'static str], cx: &mut App) {
    cx.set_global(SpaceSharing(shares_with));
}

/// The split that `panel` leaves and the sizes of the children that stay in it.
pub(crate) fn sizes_without(
    area: &DockArea,
    panel: PanelId,
    name: &str,
    cx: &App,
) -> Option<(NodeId, Vec<Pixels>)> {
    let shares_with = cx
        .try_global::<SpaceSharing>()
        .map_or(&[][..], |sharing| (sharing.0)(name));
    let shares = |node: &PaneNode| match node.kind() {
        PaneRef::Tabs { panels, .. } => panels
            .iter()
            .filter_map(|&id| area.panel(id))
            .any(|view| shares_with.contains(&view.panel_name(cx))),
        PaneRef::Split { .. } => false,
    };
    [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ]
    .into_iter()
    .find_map(|placement| {
        let mut left = None;
        area.layout(placement)?.root().walk(&mut |node| {
            let PaneRef::Split {
                children, sizes, ..
            } = node.kind()
            else {
                return;
            };
            let Some(at) = children.iter().position(
                |child| matches!(child.kind(), PaneRef::Tabs { panels, .. } if panels == [panel]),
            ) else {
                return;
            };
            let before = at.checked_sub(1).map(|ix| shares(&children[ix]));
            let after = children.get(at + 1).map(shares);
            left = sizes
                .iter()
                .map(|size| size.map(f32::from))
                .collect::<Option<Vec<_>>>()
                .map(|sizes| (node.id(), give_to_neighbours(sizes, at, before, after)));
        });
        left
    })
    .map(|(split, sizes)| (split, sizes.into_iter().map(px).collect()))
}

/// Removes slot `at`. `before` and `after` say whether that neighbour shares the slot's space,
/// `None` where there is no neighbour.
fn give_to_neighbours(
    mut sizes: Vec<f32>,
    at: usize,
    before: Option<bool>,
    after: Option<bool>,
) -> Vec<f32> {
    let freed = sizes.remove(at) + SPLIT_HANDLE_WIDTH;
    let to_before = match (before, after) {
        (None, _) => 0.0,
        (_, None) | (Some(true), Some(false)) => freed,
        (Some(false), Some(true)) => 0.0,
        _ => (freed / 2.0).floor(),
    };
    if before.is_some() {
        sizes[at - 1] += to_before;
    }
    if after.is_some() {
        sizes[at] += freed - to_before;
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_neighbours_take_the_space_of_a_panel_that_leaves() {
        let column = || vec![400.0, 100.0, 200.0, 50.0];
        for (at, before, after, left) in [
            (0, None, Some(false), [501.0, 200.0, 50.0]),
            (3, Some(false), None, [400.0, 100.0, 251.0]),
            (1, Some(false), Some(false), [450.0, 251.0, 50.0]),
            (1, Some(true), Some(true), [450.0, 251.0, 50.0]),
            (1, Some(true), Some(false), [501.0, 200.0, 50.0]),
            (1, Some(false), Some(true), [400.0, 301.0, 50.0]),
        ] {
            assert_eq!(give_to_neighbours(column(), at, before, after), left);
        }
    }
}
