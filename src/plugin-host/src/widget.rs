use crate::wit::hikari::plugin::ui::{WidgetKind, WidgetTree};
use hikari_plugin_protocol::surface::{MAX_DEPTH, MAX_DRAW_OPS, MAX_NODES, MAX_ROWS};
use std::collections::HashSet;

#[derive(Debug, PartialEq, Eq)]
pub enum WidgetError {
    EmptyTree,
    TooManyNodes(usize),
    InvalidRoot(u32),
    InvalidChild { parent: u32, child: u32 },
    Cycle(u32),
    TooDeep(usize),
    DuplicateId(String),
    TooManyRows(usize),
    TooManyDrawOps(usize),
    ChoiceOptionCount(usize),
    InvalidTreeParent { row: usize, parent: u32 },
    InvalidTabSelection { selected: u32, len: usize },
    ZeroGridColumns,
    UnreachableNodes { reachable: usize, total: usize },
}

impl std::fmt::Display for WidgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyTree => write!(f, "widget tree is empty"),
            Self::TooManyNodes(n) => write!(f, "widget tree has {n} nodes (limit {MAX_NODES})"),
            Self::InvalidRoot(r) => write!(f, "root index {r} out of bounds"),
            Self::InvalidChild { parent, child } => {
                write!(f, "node {parent} references out-of-bounds child {child}")
            }
            Self::Cycle(idx) => write!(f, "cycle or shared node detected at index {idx}"),
            Self::TooDeep(d) => write!(f, "widget tree depth {d} exceeds limit {MAX_DEPTH}"),
            Self::DuplicateId(id) => write!(f, "duplicate widget id '{id}'"),
            Self::TooManyRows(n) => write!(f, "list/tree has {n} rows (limit {MAX_ROWS})"),
            Self::TooManyDrawOps(n) => {
                write!(f, "canvas has {n} draw ops (limit {MAX_DRAW_OPS})")
            }
            Self::ChoiceOptionCount(n) => {
                write!(f, "choice widget requires 2..=4 options, got {n}")
            }
            Self::InvalidTreeParent { row, parent } => {
                write!(f, "tree row {row} references invalid parent {parent}")
            }
            Self::InvalidTabSelection { selected, len } => {
                write!(f, "selected tab {selected} out of bounds for {len} tabs")
            }
            Self::ZeroGridColumns => write!(f, "grid columns must be >= 1"),
            Self::UnreachableNodes { reachable, total } => {
                write!(f, "only {reachable} of {total} nodes reachable from root")
            }
        }
    }
}

impl std::error::Error for WidgetError {}

/// Validates a flat arena-indexed WIT `WidgetTree` against v1 structural and size caps.
pub fn validate_widget_tree(tree: &WidgetTree) -> Result<(), WidgetError> {
    if tree.nodes.is_empty() {
        return Err(WidgetError::EmptyTree);
    }
    if tree.nodes.len() > MAX_NODES {
        return Err(WidgetError::TooManyNodes(tree.nodes.len()));
    }
    let root = tree.root as usize;
    if root >= tree.nodes.len() {
        return Err(WidgetError::InvalidRoot(tree.root));
    }

    let mut seen_ids = HashSet::new();
    let mut visited = vec![false; tree.nodes.len()];
    let mut total_rows = 0usize;
    let mut total_draw_ops = 0usize;

    let mut stack: Vec<(usize, usize)> = vec![(root, 1)];
    while let Some((idx, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(WidgetError::TooDeep(depth));
        }
        if visited[idx] {
            return Err(WidgetError::Cycle(idx as u32));
        }
        visited[idx] = true;

        let node = &tree.nodes[idx];
        if let Some(id) = &node.id
            && !id.is_empty()
            && !seen_ids.insert(id.as_str())
        {
            return Err(WidgetError::DuplicateId(id.clone()));
        }

        let mut push_child = |child: u32| -> Result<(), WidgetError> {
            let c = child as usize;
            if c >= tree.nodes.len() {
                return Err(WidgetError::InvalidChild {
                    parent: idx as u32,
                    child,
                });
            }
            stack.push((c, depth + 1));
            Ok(())
        };

        match &node.kind {
            WidgetKind::Row(children) | WidgetKind::Column(children) => {
                for &child in children {
                    push_child(child)?;
                }
            }
            WidgetKind::Group(g) => {
                for &child in &g.children {
                    push_child(child)?;
                }
            }
            WidgetKind::Grid(g) => {
                if g.columns == 0 {
                    return Err(WidgetError::ZeroGridColumns);
                }
                for &child in &g.children {
                    push_child(child)?;
                }
            }
            WidgetKind::Tabs(t) => {
                if !t.tabs.is_empty() && (t.selected as usize) >= t.tabs.len() {
                    return Err(WidgetError::InvalidTabSelection {
                        selected: t.selected,
                        len: t.tabs.len(),
                    });
                }
                for tab in &t.tabs {
                    push_child(tab.body)?;
                }
            }
            WidgetKind::Choice(c) => {
                if !(2..=4).contains(&c.options.len()) {
                    return Err(WidgetError::ChoiceOptionCount(c.options.len()));
                }
            }
            WidgetKind::List(l) => {
                total_rows = total_rows.saturating_add(l.rows.len());
                if total_rows > MAX_ROWS {
                    return Err(WidgetError::TooManyRows(total_rows));
                }
            }
            WidgetKind::Tree(t) => {
                total_rows = total_rows.saturating_add(t.rows.len());
                if total_rows > MAX_ROWS {
                    return Err(WidgetError::TooManyRows(total_rows));
                }
                for (row_idx, row) in t.rows.iter().enumerate() {
                    if let Some(parent) = row.parent
                        && (parent as usize) >= row_idx
                    {
                        return Err(WidgetError::InvalidTreeParent {
                            row: row_idx,
                            parent,
                        });
                    }
                }
            }
            WidgetKind::Canvas(c) => {
                total_draw_ops = total_draw_ops.saturating_add(c.draw.len());
                if total_draw_ops > MAX_DRAW_OPS {
                    return Err(WidgetError::TooManyDrawOps(total_draw_ops));
                }
            }
            WidgetKind::Label(_)
            | WidgetKind::Button(_)
            | WidgetKind::IconButton(_)
            | WidgetKind::Text(_)
            | WidgetKind::Number(_)
            | WidgetKind::Time(_)
            | WidgetKind::Check(_)
            | WidgetKind::Radio(_)
            | WidgetKind::Dropdown(_)
            | WidgetKind::Colour(_)
            | WidgetKind::Slider(_)
            | WidgetKind::Progress(_)
            | WidgetKind::Link(_)
            | WidgetKind::Image(_)
            | WidgetKind::Empty(_) => {}
        }
    }

    let reachable = visited.iter().filter(|&&v| v).count();
    if reachable != tree.nodes.len() {
        return Err(WidgetError::UnreachableNodes {
            reachable,
            total: tree.nodes.len(),
        });
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wit::hikari::plugin::ui::{
        CanvasWidget, DrawOp, LabelWidget, ListRow, ListWidget, OptionItem, RectOp, SelectWidget,
        WidgetNode,
    };

    pub(crate) fn node(id: Option<&str>, kind: WidgetKind) -> WidgetNode {
        WidgetNode {
            id: id.map(str::to_owned),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind,
        }
    }

    fn label(id: Option<&str>) -> WidgetNode {
        node(
            id,
            WidgetKind::Label(LabelWidget {
                text: "x".into(),
                style: None,
                wrap: false,
            }),
        )
    }

    #[test]
    fn accepts_max_nodes_and_rejects_one_over() {
        let mut nodes: Vec<WidgetNode> = (0..MAX_NODES - 1).map(|_| label(None)).collect();
        let children: Vec<u32> = (0..nodes.len() as u32).collect();
        let root = nodes.len() as u32;
        nodes.push(node(Some("root"), WidgetKind::Column(children)));
        let ok = WidgetTree {
            nodes,
            root,
            menu: vec![],
            drop: false,
        };
        assert_eq!(validate_widget_tree(&ok), Ok(()));

        let mut over = ok;
        over.nodes.push(label(None));
        assert_eq!(
            validate_widget_tree(&over),
            Err(WidgetError::TooManyNodes(MAX_NODES + 1))
        );
    }

    #[test]
    fn enforces_max_depth() {
        let make = |depth: usize| {
            let mut nodes = vec![label(Some("leaf"))];
            for i in 1..depth {
                let child = (i - 1) as u32;
                nodes.push(node(None, WidgetKind::Column(vec![child])));
            }
            WidgetTree {
                root: (nodes.len() - 1) as u32,
                nodes,
                menu: vec![],
                drop: false,
            }
        };
        assert_eq!(validate_widget_tree(&make(MAX_DEPTH)), Ok(()));
        assert_eq!(
            validate_widget_tree(&make(MAX_DEPTH + 1)),
            Err(WidgetError::TooDeep(MAX_DEPTH + 1))
        );
    }

    #[test]
    fn rejects_cycle_duplicate_id_and_bad_choice() {
        let cycle = WidgetTree {
            nodes: vec![
                node(None, WidgetKind::Column(vec![1])),
                node(None, WidgetKind::Column(vec![0])),
            ],
            root: 0,
            menu: vec![],
            drop: false,
        };
        assert_eq!(validate_widget_tree(&cycle), Err(WidgetError::Cycle(0)));

        let dup = WidgetTree {
            nodes: vec![
                label(Some("a")),
                label(Some("a")),
                node(None, WidgetKind::Row(vec![0, 1])),
            ],
            root: 2,
            menu: vec![],
            drop: false,
        };
        assert_eq!(
            validate_widget_tree(&dup),
            Err(WidgetError::DuplicateId("a".into()))
        );

        let choice = WidgetTree {
            nodes: vec![node(
                Some("c"),
                WidgetKind::Choice(SelectWidget {
                    options: (0..5)
                        .map(|i| OptionItem {
                            value: i.to_string(),
                            label: i.to_string(),
                        })
                        .collect(),
                    value: None,
                    label: None,
                }),
            )],
            root: 0,
            menu: vec![],
            drop: false,
        };
        assert_eq!(
            validate_widget_tree(&choice),
            Err(WidgetError::ChoiceOptionCount(5))
        );
    }

    #[test]
    fn enforces_row_and_draw_op_caps() {
        let make_rows = |n: usize| WidgetTree {
            nodes: vec![node(
                Some("l"),
                WidgetKind::List(ListWidget {
                    rows: (0..n)
                        .map(|i| ListRow {
                            id: i.to_string(),
                            text: String::new(),
                            detail: None,
                            icon: None,
                        })
                        .collect(),
                    selected: None,
                    height: None,
                }),
            )],
            root: 0,
            menu: vec![],
            drop: false,
        };
        assert_eq!(validate_widget_tree(&make_rows(MAX_ROWS)), Ok(()));
        assert_eq!(
            validate_widget_tree(&make_rows(MAX_ROWS + 1)),
            Err(WidgetError::TooManyRows(MAX_ROWS + 1))
        );

        let make_draw = |n: usize| WidgetTree {
            nodes: vec![node(
                Some("c"),
                WidgetKind::Canvas(CanvasWidget {
                    height: 10,
                    width: None,
                    draw: (0..n)
                        .map(|_| {
                            DrawOp::Rect(RectOp {
                                x: 0.0,
                                y: 0.0,
                                w: 1.0,
                                h: 1.0,
                                fill: None,
                                stroke: None,
                                width: None,
                                radius: None,
                            })
                        })
                        .collect(),
                    name: "c".into(),
                    description: None,
                    hover: false,
                }),
            )],
            root: 0,
            menu: vec![],
            drop: false,
        };
        assert_eq!(validate_widget_tree(&make_draw(MAX_DRAW_OPS)), Ok(()));
        assert_eq!(
            validate_widget_tree(&make_draw(MAX_DRAW_OPS + 1)),
            Err(WidgetError::TooManyDrawOps(MAX_DRAW_OPS + 1))
        );
    }
}
