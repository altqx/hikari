use std::path::PathBuf;
use std::time::SystemTime;

use gpui::{App, Global};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginContentFile {
    pub plugin: String,
    pub plugin_name: String,
    pub title: String,
    pub file: PathBuf,
    /// When `file` was last written: an update keeps its path.
    pub changed: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDictionaryFiles {
    pub plugin: String,
    pub plugin_name: String,
    pub title: String,
    pub language: String,
    pub aff: PathBuf,
    pub dic: PathBuf,
    /// When `aff` and `dic` were last written.
    pub changed: [Option<SystemTime>; 2],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTextSnippet {
    pub plugin: String,
    pub plugin_name: String,
    pub title: String,
    pub prefix: String,
    pub insert: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginLayoutFile {
    pub plugin_name: String,
    pub title: String,
    /// The plugin's own folder.
    pub folder: PathBuf,
    /// Relative to `folder`. A file reached through a link counts as unreadable.
    pub file: PathBuf,
    /// When `file` was last written.
    pub changed: Option<SystemTime>,
}

/// What the plugins that are on add to the app's own lists. Panels observe it as a global.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginContent {
    pub style_catalogues: Vec<PluginContentFile>,
    pub karaoke_presets: Vec<PluginContentFile>,
    pub node_graphs: Vec<PluginContentFile>,
    pub dictionaries: Vec<PluginDictionaryFiles>,
    /// In the order the layout lists show them.
    pub layouts: Vec<PluginLayoutFile>,
    pub snippets: Vec<PluginTextSnippet>,
}

impl Global for PluginContent {}

/// Replaces the content and tells the panels, unless it is the same.
pub fn set_plugin_content(content: PluginContent, cx: &mut App) {
    if cx.try_global::<PluginContent>() != Some(&content) {
        cx.set_global(content);
    }
}

pub fn plugin_content(cx: &App) -> PluginContent {
    cx.try_global::<PluginContent>()
        .cloned()
        .unwrap_or_default()
}
