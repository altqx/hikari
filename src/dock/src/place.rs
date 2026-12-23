use std::collections::HashSet;

use gpui::{App, Axis, Bounds, Context, Pixels, Window, px};
use gpui_component::Placement;
use gpui_component::dock::{NodeId, PaneNode, PaneRef, PanelId};
use serde::{Deserialize, Serialize};

use crate::panel::{
    DockArea, DockAreaState, DockPanelEntry, DockPlacement, InsertTarget, PaneTree, PanelCatalog,
    PanelInfo, PanelState,
};
use crate::workspace::SPLIT_HANDLE_WIDTH;

/// Where a panel was docked, told by the panels around it, so it can go back there after it
/// floated or closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanelPlace {
    dock: DockPlacement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column_size: Option<f32>,
    group: Vec<String>,
    /// The splits around the group, innermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    splits: Vec<SplitPlace>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SplitPlace {
    vertical: bool,
    index: usize,
    children: Vec<Vec<String>>,
    sizes: Vec<f32>,
}

struct Target {
    insert: InsertTarget,
    split: Option<usize>,
}

impl PanelPlace {
    pub fn of(state: &DockAreaState, panel_name: &str) -> Option<Self> {
        let edge = |dock: &Option<crate::panel::DockState>, placement| {
            let dock = dock.as_ref()?;
            Some(Self {
                column_size: Some(f32::from(dock.size())),
                ..Self::within(dock.panel(), placement, panel_name)?
            })
        };
        Self::within(&state.center, DockPlacement::Center, panel_name)
            .or_else(|| edge(&state.left_dock, DockPlacement::Left))
            .or_else(|| edge(&state.right_dock, DockPlacement::Right))
            .or_else(|| edge(&state.bottom_dock, DockPlacement::Bottom))
    }

    /// Adds the panels that already left: `absent` holds their places. Panels that left one after
    /// another then go back beside each other, in any order.
    pub(crate) fn beside_absent<'a>(
        mut self,
        panel_name: &str,
        absent: impl IntoIterator<Item = &'a PanelPlace>,
    ) -> Self {
        for gone in absent.into_iter().filter(|gone| gone.dock == self.dock) {
            if self.group.iter().all(|name| gone.group.contains(name)) {
                self.group.clone_from(&gone.group);
                continue;
            }
            let Some(split) = gone.splits.first() else {
                continue;
            };
            let Some(index) = split.child_with(panel_name).filter(|ix| *ix != split.index) else {
                continue;
            };
            let seen = SplitPlace {
                index,
                ..split.clone()
            };
            match self.splits.first() {
                Some(own) if own.is_part_of(split) => self.splits[0] = seen,
                own if own.map(SplitPlace::slot) == gone.splits.get(1).map(SplitPlace::slot) => {
                    self.splits.insert(0, seen);
                }
                _ => {}
            }
        }
        self
    }

    fn within(state: &PanelState, dock: DockPlacement, panel_name: &str) -> Option<Self> {
        let mut splits = Vec::new();
        let group = find_group(state, panel_name, &mut splits)?;
        Some(Self {
            dock,
            column_size: None,
            group,
            splits,
        })
    }

    /// Puts `entry` back into `area`, in a side column of the old size if the column went away.
    /// False when no panel it was next to is docked there.
    pub fn restore(
        &self,
        area: &mut DockArea,
        entry: &DockPanelEntry,
        catalog: &PanelCatalog,
        window: &mut Window,
        cx: &mut Context<DockArea>,
    ) -> bool {
        let id_of = |name: &str, cx: &App| catalog.get(name).map(|e| e.panel_id(cx));
        let target = area
            .layout(self.dock)
            .and_then(|tree| self.target(tree, entry.name(), &|name| id_of(name, cx)));
        let Some(target) = target else {
            let Some(size) = self
                .column_size
                .filter(|_| area.layout(self.dock).is_none())
            else {
                return false;
            };
            area.add_panel_view(entry.panel_view(), self.dock, Some(px(size)), window, cx);
            return true;
        };
        let panel = entry.panel_id(cx);
        area.add_panel_view(entry.panel_view(), self.dock, None, window, cx);
        area.move_panel(panel, target.insert, window, cx);
        let sizes = target.split.and_then(|ix| {
            let tree = area.layout(self.dock)?;
            self.splits[ix].sizes_in(tree, panel, &|name| id_of(name, cx))
        });
        if let Some((split, sizes)) = sizes {
            area.set_split_sizes(split, sizes, window, cx);
        }
        true
    }

    fn target(
        &self,
        tree: &PaneTree,
        panel_name: &str,
        id_of: &dyn Fn(&str) -> Option<PanelId>,
    ) -> Option<Target> {
        let own = self.group.iter().position(|name| name == panel_name)?;
        for ix in nearest(own, self.group.len()) {
            let Some((node, at)) = id_of(&self.group[ix]).and_then(|id| tab_of(tree, id)) else {
                continue;
            };
            return Some(Target {
                insert: InsertTarget::Tabs {
                    node,
                    ix: Some(if ix < own { at + 1 } else { at }),
                    activate: true,
                },
                split: None,
            });
        }
        self.splits.iter().enumerate().find_map(|(level, split)| {
            let (node, before) = split.neighbour(tree, id_of)?;
            Some(Target {
                insert: InsertTarget::Split {
                    node,
                    placement: match (split.vertical, before) {
                        (false, false) => Placement::Right,
                        (false, true) => Placement::Left,
                        (true, false) => Placement::Bottom,
                        (true, true) => Placement::Top,
                    },
                    size: split.sizes.get(split.index).copied().map(px),
                },
                split: Some(level),
            })
        })
    }
}

impl SplitPlace {
    fn slot(&self) -> (bool, usize) {
        (self.vertical, self.index)
    }

    fn child_with(&self, panel_name: &str) -> Option<usize> {
        let holds = |names: &Vec<String>| names.iter().any(|name| name == panel_name);
        self.children.iter().position(holds)
    }

    fn is_part_of(&self, whole: &Self) -> bool {
        let mut names = self.children.iter().flatten();
        self.vertical == whole.vertical && names.all(|name| whole.child_with(name).is_some())
    }

    /// The nearest child still docked, and whether the panel goes before it.
    fn neighbour(
        &self,
        tree: &PaneTree,
        id_of: &dyn Fn(&str) -> Option<PanelId>,
    ) -> Option<(NodeId, bool)> {
        nearest(self.index, self.children.len()).find_map(|ix| {
            let ids: HashSet<_> = self.children[ix].iter().filter_map(|n| id_of(n)).collect();
            Some((widest_of(tree.root(), &ids)?, self.index < ix))
        })
    }

    /// The sizes to set when the split around `panel` holds the same children as before.
    fn sizes_in(
        &self,
        tree: &PaneTree,
        panel: PanelId,
        id_of: &dyn Fn(&str) -> Option<PanelId>,
    ) -> Option<(NodeId, Vec<Pixels>)> {
        let axis = if self.vertical {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let split = split_around(tree.root(), panel, axis)?;
        let PaneRef::Split { children, .. } = split.kind() else {
            return None;
        };
        let same = children.len() == self.children.len()
            && self.sizes.len() == children.len()
            && children
                .iter()
                .zip(&self.children)
                .enumerate()
                .all(|(ix, (child, names))| {
                    let ids = panels_in(child);
                    if ix == self.index {
                        ids.contains(&panel)
                    } else {
                        names
                            .iter()
                            .filter_map(|n| id_of(n))
                            .any(|id| ids.contains(&id))
                    }
                });
        same.then(|| (split.id(), self.sizes.iter().copied().map(px).collect()))
    }
}

fn nearest(own: usize, len: usize) -> impl Iterator<Item = usize> {
    (1..len.max(own + 1)).flat_map(move |distance| {
        [
            own.checked_sub(distance),
            Some(own + distance).filter(|ix| *ix < len),
        ]
        .into_iter()
        .flatten()
    })
}

fn find_group(
    state: &PanelState,
    panel_name: &str,
    splits: &mut Vec<SplitPlace>,
) -> Option<Vec<String>> {
    match &state.info {
        PanelInfo::Panel(_) => {
            (state.panel_name == panel_name).then(|| vec![state.panel_name.clone()])
        }
        PanelInfo::Tabs { .. } => {
            let names = names_in(state);
            names.iter().any(|name| name == panel_name).then_some(names)
        }
        PanelInfo::Stack { sizes, axis } => {
            let (index, group) = state
                .children
                .iter()
                .enumerate()
                .find_map(|(ix, child)| Some((ix, find_group(child, panel_name, splits)?)))?;
            if state.children.len() > 1 {
                splits.push(SplitPlace {
                    vertical: *axis != 0,
                    index,
                    children: state.children.iter().map(names_in).collect(),
                    sizes: sizes.iter().copied().map(f32::from).collect(),
                });
            }
            Some(group)
        }
    }
}

/// The middle group holding `panel_name`, in the window, once its splits have been laid out.
pub(crate) fn docked_rect(
    state: &DockAreaState,
    middle: Bounds<Pixels>,
    panel_name: &str,
) -> Option<Bounds<Pixels>> {
    let place = PanelPlace::of(state, panel_name).filter(|p| p.dock == DockPlacement::Center)?;
    let mut rect = middle;
    for split in place.splits.iter().rev() {
        let before = split.sizes.get(..split.index)?;
        let extent = px(*split.sizes.get(split.index)?);
        let offset = px(before.iter().map(|size| size + SPLIT_HANDLE_WIDTH).sum());
        if split.vertical {
            rect.origin.y += offset;
            rect.size.height = extent;
        } else {
            rect.origin.x += offset;
            rect.size.width = extent;
        }
    }
    (rect.size.width > px(0.0) && rect.size.height > px(0.0)).then_some(rect)
}

fn names_in(state: &PanelState) -> Vec<String> {
    match state.info {
        PanelInfo::Panel(_) => vec![state.panel_name.clone()],
        _ => state.children.iter().flat_map(names_in).collect(),
    }
}

fn panels_in(node: &PaneNode) -> HashSet<PanelId> {
    let mut found = HashSet::new();
    node.walk(&mut |node| {
        if let PaneRef::Tabs { panels, .. } = node.kind() {
            found.extend(panels.iter().copied());
        }
    });
    found
}

fn tab_of(tree: &PaneTree, panel: PanelId) -> Option<(NodeId, usize)> {
    let node = tree.find_panel_node(panel)?;
    let PaneRef::Tabs { panels, .. } = tree.find_node(node)?.kind() else {
        return None;
    };
    Some((node, panels.iter().position(|id| *id == panel)?))
}

/// The largest node holding only `ids`, else the first group holding one of them.
fn widest_of(node: &PaneNode, ids: &HashSet<PanelId>) -> Option<NodeId> {
    let held = panels_in(node);
    if held.is_disjoint(ids) {
        return None;
    }
    match node.kind() {
        PaneRef::Split { children, .. } if !held.is_subset(ids) => {
            children.iter().find_map(|child| widest_of(child, ids))
        }
        _ => Some(node.id()),
    }
}

/// The innermost split along `wanted` that holds `panel`.
fn split_around(node: &PaneNode, panel: PanelId, wanted: Axis) -> Option<&PaneNode> {
    let PaneRef::Split { axis, children, .. } = node.kind() else {
        return None;
    };
    let child = children
        .iter()
        .find(|child| panels_in(child).contains(&panel))?;
    split_around(child, panel, wanted).or_else(|| (axis == wanted).then_some(node))
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;
    use crate::panel::RootKind;

    const NAMES: [&str; 5] = ["Video", "Editor", "Grid", "Styles", "Log"];

    fn id(name: &str) -> Option<PanelId> {
        let ix = NAMES.iter().position(|n| *n == name)?;
        Some(PanelId::from_u64(ix as u64 + 1))
    }

    fn leaf(name: &str) -> PanelState {
        PanelState {
            panel_name: name.to_owned(),
            children: Vec::new(),
            info: PanelInfo::panel(serde_json::Value::Null),
        }
    }

    fn tabs(names: &[&str]) -> PanelState {
        PanelState {
            panel_name: "TabPanel".to_owned(),
            children: names.iter().map(|name| leaf(name)).collect(),
            info: PanelInfo::tabs(0),
        }
    }

    fn split(axis: Axis, sizes: &[f32], children: Vec<PanelState>) -> PanelState {
        PanelState {
            panel_name: "StackPanel".to_owned(),
            children,
            info: PanelInfo::stack(sizes.iter().copied().map(px).collect(), axis),
        }
    }

    fn insert_beside(tree: &mut PaneTree, next_to: &str, name: &str, placement: Placement) {
        let node = tree.find_panel_node(id(next_to).unwrap()).unwrap();
        tree.split(node, id(name).unwrap(), placement, Some(px(100.0)));
    }

    /// Video and Editor over Grid, as groups of one.
    fn editing_tree() -> PaneTree {
        let mut tree = PaneTree::new(RootKind::Split);
        let root = tree.root().id();
        tree.split(root, id("Grid").unwrap(), Placement::Bottom, None);
        insert_beside(&mut tree, "Grid", "Video", Placement::Top);
        insert_beside(&mut tree, "Video", "Editor", Placement::Right);
        tree
    }

    fn order(tree: &PaneTree) -> Vec<PanelId> {
        tree.panels().collect()
    }

    fn put_back(place: &PanelPlace, tree: &mut PaneTree, name: &str) -> Option<Vec<Pixels>> {
        let target = place.target(tree, name, &id)?;
        tree.insert_panel(id(name).unwrap(), target.insert);
        let split = target.split?;
        let (_, sizes) = place.splits[split].sizes_in(tree, id(name).unwrap(), &id)?;
        Some(sizes)
    }

    #[test]
    fn a_panel_goes_back_beside_its_old_neighbour_at_its_old_size() {
        let saved = DockAreaState {
            center: split(
                Axis::Vertical,
                &[400.0, 300.0],
                vec![
                    split(
                        Axis::Horizontal,
                        &[700.0, 500.0],
                        vec![tabs(&["Video"]), tabs(&["Editor"])],
                    ),
                    tabs(&["Grid"]),
                ],
            ),
            ..Default::default()
        };
        let place = PanelPlace::of(&saved, "Video").expect("docked");
        let middle = Bounds::new(point(px(0.0), px(30.0)), size(px(1201.0), px(701.0)));
        assert_eq!(
            docked_rect(&saved, middle, "Editor"),
            Some(Bounds::new(
                point(px(701.0), px(30.0)),
                size(px(500.0), px(400.0))
            ))
        );
        let mut tree = editing_tree();
        let before = order(&tree);
        tree.remove_panel(id("Video").unwrap());
        assert_eq!(
            put_back(&place, &mut tree, "Video"),
            Some(vec![px(700.0), px(500.0)])
        );
        assert_eq!(order(&tree), before);

        let json = serde_json::to_string(&place).expect("saved");
        assert_eq!(serde_json::from_str::<PanelPlace>(&json).unwrap(), place);

        let mut tree = editing_tree();
        tree.remove_panel(id("Video").unwrap());
        tree.remove_panel(id("Editor").unwrap());
        assert_eq!(
            put_back(&place, &mut tree, "Video"),
            Some(vec![px(400.0), px(300.0)]),
            "without its row it goes back above the grid"
        );
        assert_eq!(order(&tree), [id("Video").unwrap(), id("Grid").unwrap()]);
    }

    #[test]
    fn panels_that_left_together_go_back_beside_each_other_in_any_order() {
        let row = |children| split(Axis::Horizontal, &[500.0, 700.0], children);
        let column = split(
            Axis::Vertical,
            &[300.0, 200.0],
            vec![tabs(&["Editor"]), tabs(&["Grid"])],
        );
        let full = DockAreaState {
            center: row(vec![tabs(&["Video"]), column]),
            ..Default::default()
        };
        let without_editor = DockAreaState {
            center: row(vec![tabs(&["Video"]), tabs(&["Grid"])]),
            ..Default::default()
        };
        let editor = PanelPlace::of(&full, "Editor").expect("docked");
        let grid = PanelPlace::of(&without_editor, "Grid")
            .expect("docked")
            .beside_absent("Grid", [&editor]);

        for (first, second) in [("Editor", "Grid"), ("Grid", "Editor")] {
            let place = |name| if name == "Grid" { &grid } else { &editor };
            let mut tree = PaneTree::new(RootKind::Split);
            let root = tree.root().id();
            tree.split(root, id("Video").unwrap(), Placement::Right, None);
            put_back(place(first), &mut tree, first);
            assert_eq!(
                put_back(place(second), &mut tree, second),
                Some(vec![px(300.0), px(200.0)]),
                "one above the other, {first} first"
            );
            assert_eq!(
                order(&tree),
                ["Video", "Editor", "Grid"].map(|name| id(name).unwrap())
            );
        }

        let moved = DockAreaState {
            center: split(
                Axis::Vertical,
                &[400.0, 400.0],
                vec![tabs(&["Grid"]), tabs(&["Video"])],
            ),
            ..Default::default()
        };
        let own = PanelPlace::of(&moved, "Grid").expect("docked");
        assert_eq!(own.clone().beside_absent("Grid", [&editor]), own);
    }

    #[test]
    fn a_tab_goes_back_between_its_old_neighbours_and_never_to_a_strange_group() {
        let saved = DockAreaState {
            center: split(
                Axis::Horizontal,
                &[800.0, 400.0],
                vec![tabs(&["Grid"]), tabs(&["Editor", "Styles", "Log"])],
            ),
            ..Default::default()
        };
        let place = PanelPlace::of(&saved, "Styles").expect("docked");
        let mut tree = PaneTree::new(RootKind::Split);
        let root = tree.root().id();
        tree.split(root, id("Grid").unwrap(), Placement::Right, None);
        insert_beside(&mut tree, "Grid", "Log", Placement::Right);
        let group = tree.find_panel_node(id("Log").unwrap()).unwrap();
        put_back(&place, &mut tree, "Styles");
        assert_eq!(
            tab_of(&tree, id("Styles").unwrap()),
            Some((group, 0)),
            "before Log, which came after it"
        );

        let mut elsewhere = PaneTree::new(RootKind::Split);
        let root = elsewhere.root().id();
        elsewhere.split(root, id("Video").unwrap(), Placement::Right, None);
        assert!(place.target(&elsewhere, "Styles", &id).is_none());
    }
}
