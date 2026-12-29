use hikari_automation::{is_builtin_script, script_file_name};
use hikari_lua_protocol::{ScriptState, ScriptStatus};

pub const PANEL_AUTOMATION: &str = "hikari.automation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptRowState {
    Loading,
    Ready,
    Running,
    Failed,
    Unavailable,
    Disabled,
}

impl ScriptRowState {
    pub fn from_protocol(state: ScriptState) -> Self {
        match state {
            ScriptState::Loading => Self::Loading,
            ScriptState::Ready => Self::Ready,
            ScriptState::Running => Self::Running,
            ScriptState::LoadFailed => Self::Failed,
            ScriptState::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroRow {
    pub script_path: String,
    pub ordinal: usize,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRow {
    pub path: String,
    pub name: String,
    pub description: String,
    pub state: ScriptRowState,
    pub error: String,
    pub built_in: bool,
    pub macros: Vec<MacroRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroMenuNode {
    Item {
        label: String,
        script_path: String,
        ordinal: usize,
    },
    Submenu {
        object_name: String,
        title: String,
        path: String,
        children: Vec<MacroMenuNode>,
    },
}

/// Splits `/` segments in registered macro names into nested submenus preserving registration order.
pub fn build_macro_menu_tree(scripts: &[ScriptRow]) -> Vec<MacroMenuNode> {
    let mut root: Vec<MacroMenuNode> = Vec::new();
    for script in scripts {
        if script.state != ScriptRowState::Ready && script.state != ScriptRowState::Running {
            continue;
        }
        for m in &script.macros {
            let parts: Vec<&str> = m.name.split('/').filter(|s| !s.is_empty()).collect();
            if parts.is_empty() {
                continue;
            }
            insert_macro_node(&mut root, &parts, "", m);
        }
    }
    root
}

fn insert_macro_node(nodes: &mut Vec<MacroMenuNode>, parts: &[&str], prefix: &str, m: &MacroRow) {
    if parts.len() == 1 {
        let leaf = parts[0];
        nodes.push(MacroMenuNode::Item {
            label: leaf.to_owned(),
            script_path: m.script_path.clone(),
            ordinal: m.ordinal,
        });
        return;
    }
    let head = parts[0];
    let sub_path = if prefix.is_empty() {
        head.to_owned()
    } else {
        format!("{prefix}/{head}")
    };
    let sub_id = format!("macroMenu_{sub_path}");
    if let Some(pos) = nodes
        .iter()
        .position(|n| matches!(n, MacroMenuNode::Submenu { path, .. } if path == &sub_path))
    {
        if let MacroMenuNode::Submenu { children, .. } = &mut nodes[pos] {
            insert_macro_node(children, &parts[1..], &sub_path, m);
        }
    } else {
        let mut children = Vec::new();
        insert_macro_node(&mut children, &parts[1..], &sub_path, m);
        nodes.push(MacroMenuNode::Submenu {
            object_name: sub_id,
            title: head.to_owned(),
            path: sub_path,
            children,
        });
    }
}

#[derive(Default)]
pub struct AutomationPanelController {
    scripts: Vec<ScriptRow>,
    disabled_autoload: Vec<String>,
}

impl AutomationPanelController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scripts(&self) -> &[ScriptRow] {
        &self.scripts
    }

    pub fn set_autoload(&mut self, disabled_paths: Vec<String>) {
        self.disabled_autoload = disabled_paths;
        self.sync_disabled_rows();
    }

    pub fn upsert_status(&mut self, status: &ScriptStatus) {
        let built_in = is_builtin_script(&status.path);
        let name = if !status.info.name.is_empty() {
            status.info.name.clone()
        } else {
            script_file_name(&status.path).to_owned()
        };
        let macros: Vec<MacroRow> = status
            .info
            .macros
            .iter()
            .enumerate()
            .map(|(ordinal, m)| MacroRow {
                script_path: status.path.clone(),
                ordinal,
                name: m.name.clone(),
                description: m.description.clone(),
            })
            .collect();

        let row = ScriptRow {
            path: status.path.clone(),
            name,
            description: status.info.description.clone(),
            state: ScriptRowState::from_protocol(status.state),
            error: status.error.clone(),
            built_in,
            macros,
        };

        if let Some(existing) = self.scripts.iter_mut().find(|s| s.path == status.path) {
            *existing = row;
        } else {
            self.scripts.push(row);
        }
        self.sync_disabled_rows();
    }

    fn sync_disabled_rows(&mut self) {
        self.scripts.retain(|s| {
            s.state != ScriptRowState::Disabled || self.disabled_autoload.contains(&s.path)
        });
        for path in &self.disabled_autoload {
            if !self.scripts.iter().any(|s| &s.path == path) {
                self.scripts.push(ScriptRow {
                    path: path.clone(),
                    name: script_file_name(path).to_owned(),
                    description: String::new(),
                    state: ScriptRowState::Disabled,
                    error: String::new(),
                    built_in: false,
                    macros: Vec::new(),
                });
            }
        }
    }
}
