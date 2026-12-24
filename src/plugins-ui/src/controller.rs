use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeState, RetiredBuiltInPlugin};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginsTab {
    #[default]
    Installed,
    Marketplace,
    Updates,
    Disabled,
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
        if self.tab != tab && matches!(tab, PluginsTab::Updates | PluginsTab::Disabled) {
            self.selected = None;
        }
        self.tab = tab;
    }

    pub fn select(&mut self, target: Option<SelectedPluginTarget>) {
        self.selected = target;
    }

    /// Selects the view's first plugin when the selected one is gone.
    pub fn choose_a_plugin(
        &mut self,
        state: &PluginRuntimeState,
        in_view: impl Fn(&ManagedPluginSnapshot) -> bool,
    ) {
        let gone = match &self.selected {
            None => true,
            Some(SelectedPluginTarget::Installed(id)) => {
                !state.listed_plugins().contains_key(id.as_str())
            }
            Some(_) => false,
        };
        if gone && self.tab != PluginsTab::Marketplace {
            self.selected = state
                .listed_plugins()
                .into_values()
                .find(|plugin| in_view(plugin))
                .map(|plugin| SelectedPluginTarget::Installed(plugin.id.clone()));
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
