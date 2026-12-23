use std::fs::File;
use std::io::Read as _;

use hikari_api::host::{
    FormatInfo, PluginCommandInfo, PluginHost, PluginReview, PluginRun, PluginState,
    StatusItemChange, StatusItemSet,
};
use hikari_plugin_protocol::conditions::ConditionFacts;
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugins_ui::{
    ManagedPluginSnapshot, PluginRuntimeGlobal, StatusItemOutcome, api_commands, plugin_formats,
    queue_plugin_command, set_status_item,
};
use serde_json::{Value, json};

use super::AfterCallQueue;
use super::packages::PackageDesk;
use super::ports::AppCell;

const MANIFEST_FILE: &str = "hikari-plugin.json";
const LARGEST_MANIFEST: u64 = 1024 * 1024;

pub(super) struct PluginsPort<'a, 'b, 'p> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) after: AfterCallQueue,
    /// Read before the call, which holds the open documents while it runs.
    pub(super) facts: ConditionFacts,
    pub(super) packages: Option<&'p mut PackageDesk>,
}

impl PluginsPort<'_, '_, '_> {
    fn about_package(
        &mut self,
        package: &str,
        approved: Option<&str>,
    ) -> Result<PluginReview, String> {
        match self.packages.as_deref_mut() {
            Some(desk) => desk.answer(package, approved),
            None => Err("This call can't wait for a package to be read.".to_owned()),
        }
    }

    fn known<R>(&self, read: impl FnOnce(&[ManagedPluginSnapshot]) -> R) -> R {
        let mut plugins: Vec<ManagedPluginSnapshot> = self.cx.read(|cx| {
            cx.try_global::<PluginRuntimeGlobal>()
                .map(|rt| rt.with_state(|st| st.plugins.values().cloned().collect()))
                .unwrap_or_default()
        });
        plugins.sort_by(|a, b| a.id.cmp(&b.id));
        read(&plugins)
    }

    fn commands(&self, plugin: &str) -> Vec<PluginCommandInfo> {
        let commands = self.cx.read(|cx| api_commands(plugin, &self.facts, cx));
        commands
            .into_iter()
            .map(|command| PluginCommandInfo {
                id: command.id,
                title: command.title,
                enabled: command.unavailable.is_none(),
                disabled_reason: command.unavailable.unwrap_or_default(),
                keys: Vec::new(),
            })
            .collect()
    }
}

impl PluginHost for PluginsPort<'_, '_, '_> {
    fn plugins(&self) -> Vec<PluginState> {
        self.known(|plugins| {
            plugins
                .iter()
                .map(|plugin| PluginState {
                    id: plugin.id.clone(),
                    name: plugin.name.clone(),
                    version: plugin.version.clone(),
                    description: plugin.summary.clone(),
                    source: if plugin.official {
                        "marketplace"
                    } else {
                        "file"
                    }
                    .to_owned(),
                    signed: plugin.pinned_key.is_some(),
                    enabled: plugin.enabled,
                    full_trust: plugin.tier == TrustTier::Unrestricted,
                    revoked: plugin.revoked_reason.is_some(),
                    commands: self.commands(&plugin.id),
                })
                .collect()
        })
    }

    fn formats(&self) -> Vec<FormatInfo> {
        let formats = self.cx.read(plugin_formats).into_iter();
        formats
            .map(|known| FormatInfo {
                id: known.id,
                plugin: known.plugin,
                name: known.format.title,
                extensions: known.format.extensions,
                can_import: known.format.imports,
                can_export: known.format.exports,
            })
            .collect()
    }

    fn manifest(&self, plugin: &str) -> Option<String> {
        let root = self.known(|plugins| {
            let known = plugins.iter().find(|known| known.id == plugin)?;
            Some(known.package_root.clone())
        })?;
        let mut text = String::new();
        let file = File::open(root.join(MANIFEST_FILE)).ok()?;
        file.take(LARGEST_MANIFEST).read_to_string(&mut text).ok()?;
        Some(text)
    }

    fn run(&mut self, plugin: &str, command: &str, via: &str) -> PluginRun {
        if !self.known(|plugins| plugins.iter().any(|known| known.id == plugin)) {
            return PluginRun::NotInstalled;
        }
        let commands = self.commands(plugin);
        if commands.is_empty() {
            return PluginRun::NotRunning;
        }
        let Some(found) = commands.into_iter().find(|known| known.id == command) else {
            return PluginRun::UnknownCommand;
        };
        if !found.enabled {
            return PluginRun::Disabled;
        }
        let via = if via == "ai" { "ai" } else { "api" };
        let plugin = plugin.to_owned();
        self.after.borrow_mut().push(Box::new(move |cx| {
            let _ = queue_plugin_command(&plugin, &found.id, json!({}), via, None, cx);
        }));
        PluginRun::Ran
    }

    fn set_status_item(&mut self, plugin: &str, change: &StatusItemChange) -> StatusItemSet {
        let mut fields = json!({ "item": change.id });
        let texts = [
            ("text", &change.text),
            ("icon", &change.icon),
            ("tooltip", &change.tooltip),
            ("tone", &change.tone),
        ];
        for (name, value) in texts {
            if let Some(value) = value {
                fields[name] = Value::from(value.as_str());
            }
        }
        if let Some(visible) = change.visible {
            fields["visible"] = Value::Bool(visible);
        }
        match self.cx.update(|cx| set_status_item(plugin, &fields, cx)) {
            StatusItemOutcome::Set => StatusItemSet::Set,
            StatusItemOutcome::NotRunning => StatusItemSet::NotRunning,
            StatusItemOutcome::UnknownItem => StatusItemSet::UnknownItem,
            StatusItemOutcome::Empty => StatusItemSet::Empty,
        }
    }

    fn review(&mut self, package: &str) -> Result<PluginReview, String> {
        self.about_package(package, None)
    }

    fn install(&mut self, package: &str, digest: &str) -> Result<PluginReview, String> {
        self.about_package(package, Some(digest))
    }
}
