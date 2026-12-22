use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::graph::{GraphProblem, NodeGraph, graph_json, is_graph_name, parse_graph};
use crate::validation::holds_lua;

/// Folder name storing saved node-effect graphs inside user config or `.hikari/`.
pub const NODE_GRAPH_FOLDER: &str = "node-effects";

const MAX_GRAPH_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Returns a project's node-effect graph folder (`<project>/.hikari/node-effects`).
pub fn project_node_graph_folder(project: &Path) -> PathBuf {
    project.join(".hikari").join(NODE_GRAPH_FOLDER)
}

/// Validates a plugin-bundled graph file's raw bytes using the same parser as [`NodeGraphLibrary`].
pub fn plugin_graph_problem(bytes: &[u8]) -> Option<String> {
    if bytes.len() as u64 > MAX_GRAPH_FILE_BYTES {
        return Some("isn\u{2019}t a node-effect graph: file exceeds size limit".to_owned());
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => {
            return Some("isn\u{2019}t a node-effect graph: file is not UTF-8".to_owned());
        }
    };
    match parse_graph(text) {
        Ok(_) => None,
        Err(problem) => Some(format!(
            "isn\u{2019}t a node-effect graph: {}",
            problem.message
        )),
    }
}

/// Where a graph or a template that the user puts in a document comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertOrigin {
    /// Written in the editor or already in the document.
    Editor,
    /// Ships with HikariSub.
    Shipped,
    OwnLibrary {
        lua_approved: bool,
    },
    ProjectLibrary,
    Plugin,
    Clipboard,
}

impl InsertOrigin {
    /// Whether a trusted document stays trusted with new Lua from here.
    pub fn keeps_lua_trust(self) -> bool {
        match self {
            Self::Editor | Self::Shipped => true,
            Self::OwnLibrary { lua_approved } => lua_approved,
            Self::ProjectLibrary | Self::Plugin | Self::Clipboard => false,
        }
    }
}

/// Directory-backed library of saved `<name>.json` node-effect graphs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeGraphLibrary {
    folder: PathBuf,
}

impl NodeGraphLibrary {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn file_of(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.json"))
    }

    fn lua_asks_file_of(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.lua-asks"))
    }

    /// Whether the saved graph `name` holds Lua that the user had not approved when it was saved.
    pub fn lua_asks(&self, name: &str) -> bool {
        is_graph_name(name) && self.lua_asks_file_of(name).exists()
    }

    fn mark_lua_asks(&self, name: &str) -> bool {
        fs::create_dir_all(&self.folder).is_ok()
            && File::create(self.lua_asks_file_of(name)).is_ok_and(|mark| mark.sync_all().is_ok())
    }

    fn clear_lua_asks(&self, name: &str) -> bool {
        !self.lua_asks(name) || fs::remove_file(self.lua_asks_file_of(name)).is_ok()
    }

    /// Lists all valid saved graph names in sorted order.
    pub fn names(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_file())
                && path.extension().and_then(|e| e.to_str()) == Some("json")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && is_graph_name(stem)
            {
                out.push(stem.to_owned());
            }
        }
        out.sort();
        out
    }

    /// Returns whether a saved graph file exists for `name`.
    pub fn contains(&self, name: &str) -> bool {
        is_graph_name(name) && self.file_of(name).is_file()
    }

    /// Loads and parses the saved graph named `name`.
    pub fn load(&self, name: &str) -> Result<NodeGraph, GraphProblem> {
        if !is_graph_name(name) {
            return Err(GraphProblem::new(
                "",
                "",
                "there is no saved graph of that name",
            ));
        }
        let Ok(file) = File::open(self.file_of(name)) else {
            return Err(GraphProblem::new(
                "",
                "",
                "there is no saved graph of that name",
            ));
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_GRAPH_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            return Err(GraphProblem::new(
                "",
                "",
                "there is no saved graph of that name",
            ));
        }
        if bytes.len() as u64 > MAX_GRAPH_FILE_BYTES {
            return Err(GraphProblem::new(
                "",
                "",
                "the graph file exceeds the size limit",
            ));
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| GraphProblem::new("", "", "the graph file is not UTF-8"))?;
        parse_graph(text)
    }

    /// Atomically saves `graph` under `<name>.json`, replacing any existing graph of the same name.
    /// With `lua_asks`, Lua in it asks before it runs in the documents it is later added to.
    pub fn save(&self, name: &str, graph: &NodeGraph, lua_asks: bool) -> bool {
        if !is_graph_name(name) {
            return false;
        }
        let lua_asks = lua_asks && holds_lua(graph);
        if lua_asks && !self.mark_lua_asks(name) {
            return false;
        }
        if fs::create_dir_all(&self.folder).is_err() {
            return false;
        }
        let Ok(mut payload) = serde_json::to_string_pretty(&graph_json(graph)) else {
            return false;
        };
        payload.push('\n');
        let file = self.file_of(name);
        let partial = self.folder.join(format!("{name}.json.partial"));
        if fs::write(&partial, payload.as_bytes()).is_err() {
            let _ = fs::remove_file(&partial);
            return false;
        }
        if fs::rename(&partial, &file).is_err() {
            let _ = fs::remove_file(&partial);
            return false;
        }
        lua_asks || self.clear_lua_asks(name)
    }

    /// Removes the saved graph file for `name`.
    pub fn remove(&self, name: &str) -> bool {
        is_graph_name(name)
            && fs::remove_file(self.file_of(name)).is_ok()
            && self.clear_lua_asks(name)
    }

    /// Renames `from` to `to`, refusing invalid names or collisions with an existing different graph.
    pub fn rename(&self, from: &str, to: &str) -> bool {
        if !self.contains(from) || !is_graph_name(to) {
            return false;
        }
        let from_path = self.file_of(from);
        let to_path = self.file_of(to);
        let same_file = fs::canonicalize(&from_path)
            .ok()
            .zip(fs::canonicalize(&to_path).ok())
            .is_some_and(|(a, b)| a == b);
        if self.contains(to) && !same_file {
            return false;
        }
        let lua_asks = self.lua_asks(from);
        if lua_asks && !self.mark_lua_asks(to) {
            return false;
        }
        if fs::rename(from_path, to_path).is_err() {
            return false;
        }
        same_file || self.clear_lua_asks(if lua_asks { from } else { to })
    }

    /// Moves `name` into `other`'s folder; refused when `other` already contains `name`. With
    /// `lua_asks`, Lua in it asks from now on, as for [`Self::save`].
    pub fn move_to(&self, name: &str, other: &Self, lua_asks: bool) -> bool {
        if !self.contains(name) || other.contains(name) {
            return false;
        }
        let holds_lua = self.load(name).map_or(true, |graph| holds_lua(&graph));
        let marked = if lua_asks && holds_lua {
            other.mark_lua_asks(name)
        } else {
            other.clear_lua_asks(name)
        };
        if !marked {
            return false;
        }
        if fs::create_dir_all(&other.folder).is_err() {
            return false;
        }
        let src = self.file_of(name);
        let dst = other.file_of(name);
        if fs::copy(&src, &dst).is_err() {
            return false;
        }
        fs::remove_file(src).is_ok() && self.clear_lua_asks(name)
    }
}
