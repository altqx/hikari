use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeState, RetiredBuiltInPlugin};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginsTab {
    #[default]
    Installed,
    Marketplace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectedPluginTarget {
    Installed(String),
    RetiredBuiltIn(String),
}

/// What the details pane of the Plugins panel shows.
#[derive(Clone, Debug)]
pub enum ChosenPlugin {
    Installed(Box<ManagedPluginSnapshot>),
    BuiltIn(RetiredBuiltInPlugin),
}

/// Pure UI controller for the dockable right-side-bar Plugins extensions view (#1657).
#[derive(Clone, Debug, Default)]
pub struct PluginsPanelController {
    pub tab: PluginsTab,
    pub selected: Option<SelectedPluginTarget>,
}

impl PluginsPanelController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_tab(&mut self, tab: PluginsTab) {
        self.tab = tab;
    }

    pub fn select(&mut self, target: Option<SelectedPluginTarget>) {
        self.selected = target;
    }

    /// Selects the first installed plugin when the selected one is gone.
    pub fn choose_a_plugin(&mut self, state: &PluginRuntimeState) {
        let gone = match &self.selected {
            None => true,
            Some(SelectedPluginTarget::Installed(id)) => {
                !state.listed_plugins().contains_key(id.as_str())
            }
            Some(_) => false,
        };
        if gone && self.tab == PluginsTab::Installed {
            self.selected = state
                .listed_plugins()
                .keys()
                .next()
                .map(|id| SelectedPluginTarget::Installed((*id).to_owned()));
        }
    }

    pub fn chosen(&self, state: &PluginRuntimeState) -> Option<ChosenPlugin> {
        match self.selected.as_ref()? {
            SelectedPluginTarget::Installed(id) => state
                .listed_plugins()
                .get(id.as_str())
                .map(|plugin| ChosenPlugin::Installed(Box::new((*plugin).clone()))),
            SelectedPluginTarget::RetiredBuiltIn(id) => state
                .retired_built_ins
                .iter()
                .find(|built_in| &built_in.id == id)
                .cloned()
                .map(ChosenPlugin::BuiltIn),
        }
    }
}
