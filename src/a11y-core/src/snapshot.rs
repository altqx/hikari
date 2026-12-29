use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

/// Error returned when parsing a GPUI accessibility tree JSON dump fails.
#[derive(Debug)]
pub enum SnapshotError {
    Json(serde_json::Error),
    MissingRoot,
    UnknownRoot(String),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(err) => write!(f, "invalid accessibility tree JSON: {err}"),
            Self::MissingRoot => write!(f, "accessibility tree JSON has no root"),
            Self::UnknownRoot(id) => write!(f, "accessibility tree root {id:?} missing from nodes"),
        }
    }
}

impl std::error::Error for SnapshotError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(err) => Some(err),
            Self::MissingRoot | Self::UnknownRoot(_) => None,
        }
    }
}

impl From<serde_json::Error> for SnapshotError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

/// Owned data for one node in a parsed [`A11yTreeSnapshot`].
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct A11yNodeData {
    #[serde(default)]
    pub accesskit_id: String,
    #[serde(default)]
    pub children: Vec<String>,
    pub element_id: Option<String>,
    pub view: Option<String>,
    #[serde(default)]
    pub synthetic: bool,
    #[serde(default)]
    pub aria: A11yAriaData,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct A11yAriaData {
    #[serde(default)]
    pub role: String,
    #[serde(default, rename = "on_action")]
    pub actions: Vec<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
    pub keyboard_shortcut: Option<String>,
    pub access_key: Option<String>,
    pub placeholder: Option<String>,
    pub tooltip: Option<String>,
    pub role_description: Option<String>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub toggled: Option<String>,
    pub orientation: Option<String>,
    pub numeric_value: Option<f64>,
    pub min_numeric_value: Option<f64>,
    pub max_numeric_value: Option<f64>,
    pub numeric_value_step: Option<f64>,
    pub level: Option<usize>,
    pub position_in_set: Option<usize>,
    pub size_of_set: Option<usize>,
    pub row_index: Option<usize>,
    pub column_index: Option<usize>,
    pub row_count: Option<usize>,
    pub column_count: Option<usize>,
}

/// Borrowed view of one node inside an [`A11yTreeSnapshot`].
#[derive(Clone, Copy, Debug)]
pub struct A11yNodeView<'a> {
    data: &'a A11yNodeData,
}

impl<'a> A11yNodeView<'a> {
    pub fn data(&self) -> &'a A11yNodeData {
        self.data
    }

    pub fn accesskit_id(&self) -> &'a str {
        &self.data.accesskit_id
    }

    pub fn role(&self) -> &'a str {
        &self.data.aria.role
    }

    pub fn name(&self) -> Option<&'a str> {
        self.data.aria.label.as_deref()
    }

    pub fn supports_action(&self, action: &str) -> bool {
        self.data.aria.actions.iter().any(|a| a == action)
    }
}

/// Parsed accessibility tree snapshot from `gpui::Window::debug_a11y_tree_json`.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yTreeSnapshot {
    root: String,
    gpui_focus: Option<String>,
    active_descendant_focus: Option<String>,
    nodes: BTreeMap<String, A11yNodeData>,
}

#[derive(Deserialize)]
struct RawTree {
    root: Option<String>,
    gpui_focus: Option<String>,
    active_descendant_focus: Option<String>,
    #[serde(default)]
    nodes: BTreeMap<String, A11yNodeData>,
}

impl A11yTreeSnapshot {
    /// Parses the JSON produced by `gpui::Window::debug_a11y_tree_json`.
    pub fn parse_gpui_debug_json(json: &str) -> Result<Self, SnapshotError> {
        let raw: RawTree = serde_json::from_str(json)?;
        let root = raw.root.ok_or(SnapshotError::MissingRoot)?;
        if !raw.nodes.contains_key(&root) {
            return Err(SnapshotError::UnknownRoot(root));
        }
        Ok(Self {
            root,
            gpui_focus: raw.gpui_focus,
            active_descendant_focus: raw.active_descendant_focus,
            nodes: raw.nodes,
        })
    }

    pub fn node(&self, id: &str) -> Option<A11yNodeView<'_>> {
        self.nodes.get(id).map(|data| A11yNodeView { data })
    }

    pub fn root(&self) -> A11yNodeView<'_> {
        self.node(&self.root).expect("validated root")
    }

    /// Resolves effective focus: `active_descendant_focus` if present, otherwise `gpui_focus`.
    pub fn focused(&self) -> Option<A11yNodeView<'_>> {
        self.active_descendant_focus
            .as_deref()
            .and_then(|id| self.node(id))
            .or_else(|| self.gpui_focus.as_deref().and_then(|id| self.node(id)))
    }

    /// Depth-first pre-order traversal starting from the window root.
    pub fn walk(&self) -> Vec<A11yNodeView<'_>> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![self.root()];
        while let Some(node) = stack.pop() {
            out.push(node);
            for child in node.data.children.iter().rev() {
                if let Some(child_view) = self.node(child) {
                    stack.push(child_view);
                }
            }
        }
        out
    }

    pub fn find_by_role_and_name(&self, role: &str, name: &str) -> Option<A11yNodeView<'_>> {
        self.walk()
            .into_iter()
            .find(|node| node.role() == role && node.name() == Some(name))
    }

    pub fn has_node(&self, role: &str, name: &str) -> bool {
        self.find_by_role_and_name(role, name).is_some()
    }

    pub fn nodes_with_role(&self, role: &str) -> Vec<A11yNodeView<'_>> {
        self.walk()
            .into_iter()
            .filter(|node| node.role() == role)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
        "root": "a",
        "gpui_focus": "b",
        "active_descendant_focus": "d",
        "frame": {
            "frame_number": 3,
            "window_title": "HikariSub",
            "node_count": 4,
            "tab_stop_count": 2,
            "scale_factor": 1.0
        },
        "nodes": {
            "a": {
                "accesskit_id": "1",
                "children": ["b"],
                "aria": { "role": "Window", "label": "HikariSub" }
            },
            "b": {
                "accesskit_id": "2",
                "children": ["c", "d"],
                "aria": {
                    "role": "Table",
                    "label": "Subtitle lines",
                    "row_count": 50000,
                    "column_count": 13
                }
            },
            "c": {
                "accesskit_id": "101",
                "synthetic": true,
                "aria": {
                    "role": "ColumnHeader",
                    "label": "Text",
                    "column_index": 12
                }
            },
            "d": {
                "accesskit_id": "9001",
                "synthetic": true,
                "aria": {
                    "role": "GridCell",
                    "label": "line 5",
                    "description": "5, Text",
                    "row_index": 4,
                    "column_index": 12,
                    "selected": true,
                    "expanded": false,
                    "on_action": ["Focus", "Expand"]
                }
            }
        }
    }"#;

    #[test]
    fn parses_gpui_debug_json_and_resolves_active_descendant_focus() {
        let tree = A11yTreeSnapshot::parse_gpui_debug_json(SAMPLE_JSON).unwrap();
        assert_eq!(tree.root().role(), "Window");
        assert!(tree.has_node("Table", "Subtitle lines"));
        assert!(tree.has_node("ColumnHeader", "Text"));

        let focused = tree.focused().unwrap();
        assert_eq!(focused.role(), "GridCell");
        assert_eq!(focused.name(), Some("line 5"));
        assert_eq!(focused.accesskit_id(), "9001");
        let aria = &focused.data().aria;
        assert_eq!(aria.description.as_deref(), Some("5, Text"));
        assert_eq!(aria.row_index, Some(4));
        assert_eq!(aria.column_index, Some(12));
        assert_eq!(aria.selected, Some(true));
        assert_eq!(aria.expanded, Some(false));
        assert!(focused.supports_action("Expand"));
    }

    #[test]
    fn rejects_missing_or_unknown_root() {
        assert!(matches!(
            A11yTreeSnapshot::parse_gpui_debug_json(r#"{"nodes":{}}"#),
            Err(SnapshotError::MissingRoot)
        ));
        assert!(matches!(
            A11yTreeSnapshot::parse_gpui_debug_json(r#"{"root":"z","nodes":{}}"#),
            Err(SnapshotError::UnknownRoot(id)) if id == "z"
        ));
    }
}
