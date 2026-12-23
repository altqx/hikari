use std::rc::Rc;

use gpui::{App, Global};
use hikari_plugin_protocol::manifest::Manifest;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginProgramState {
    Ready,
    /// The plugin has no program for this kind of computer.
    Unavailable,
    /// It isn't downloaded; `problem` says why the last try failed.
    Missing {
        problem: Option<String>,
    },
    Downloading,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginProgram {
    pub id: String,
    pub title: String,
    pub state: PluginProgramState,
}

/// A language server of a plugin that ended too often to be started again by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoppedServer {
    pub id: String,
    pub title: String,
    pub reason: String,
}

/// The app's side of the programs and language servers plugins bring. The app redraws its windows
/// when one of these answers changes.
pub trait PluginProgramControl {
    fn programs(&self, plugin: &str, manifest: &Manifest) -> Vec<PluginProgram>;

    /// Downloads the plugin's missing programs in the background.
    fn download(&self, plugin: &str, manifest: &Manifest);

    fn stopped_servers(&self, plugin: &str) -> Vec<StoppedServer>;

    fn start_server_again(&self, plugin: &str, server: &str);
}

#[derive(Clone)]
pub struct PluginProgramControls(pub Rc<dyn PluginProgramControl>);

impl Global for PluginProgramControls {}

impl PluginProgramControls {
    pub(crate) fn of(cx: &App) -> Option<Rc<dyn PluginProgramControl>> {
        cx.try_global::<Self>().map(|controls| controls.0.clone())
    }
}
