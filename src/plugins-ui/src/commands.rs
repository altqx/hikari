use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_plugin_protocol::conditions::{ConditionFacts, failing_condition};
use hikari_plugin_protocol::manifest::{Command, Manifest, MenuLocation};
use hikari_plugin_runtime::process::{RunRefusal, Via};
use hikari_shell::{
    CommandAvailability, CommandCaller, CommandError, CommandRegistry, LiteralMenuItem,
    MenuContributions, MenuItem, ToastLevel, active_shell_window,
};
use hikari_theme::plugin_icon_role;
use serde_json::{Value, json};

use crate::processes::{
    CommandDone, plugin_load_error, queue_plugin_command, queue_read_tool, takes_commands,
};
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeGlobal, PluginRuntimeState};
use crate::wiring::{notice, tr};

const COMMAND_PREFIX: &str = "plugin.";
const MENU_SECTION: &str = "10-plugin-commands";
const MENUS: [(MenuLocation, &str); 3] = [
    (MenuLocation::MenuBar, "automation"),
    (MenuLocation::Grid, "grid.context"),
    (MenuLocation::LineEditor, "lineEditor.context"),
];

/// What the active window offers the `when` conditions of plugin commands; supplied by the app.
#[derive(Clone)]
pub struct CommandConditions(pub Arc<dyn Fn(&App) -> ConditionFacts + Send + Sync>);

impl Global for CommandConditions {}

/// A plugin command as the command palette lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPaletteCommand {
    /// The command's id in [`CommandRegistry`].
    pub id: String,
    pub title: String,
    pub plugin_name: String,
    pub description: String,
    pub icon: String,
    /// Why the command can't run now, in the user's language.
    pub unavailable: Option<String>,
}

/// A plugin command as the shared API lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginApiCommand {
    /// The id in the plugin's manifest.
    pub id: String,
    pub title: String,
    /// Why the command can't run now, in the user's language.
    pub unavailable: Option<String>,
}

/// What the conditions of plugin commands see now.
pub fn command_facts(cx: &App) -> ConditionFacts {
    cx.try_global::<CommandConditions>()
        .map(|conditions| (conditions.0)(cx))
        .unwrap_or_default()
}

fn reason(condition: &str) -> &'static str {
    match condition {
        "document" => "plugins-needs-an-open-file",
        "!document" => "plugins-works-only-without-an-open-076acc74",
        "selection" => "plugins-needs-a-selection",
        "!selection" => "plugins-works-only-without-a-selection",
        "multipleLines" => "plugins-needs-two-or-more-selected",
        "!multipleLines" => "plugins-works-only-with-one-line",
        "video" => "plugins-needs-an-open-video",
        "!video" => "plugins-works-only-without-an-open-a9d41019",
        "audio" => "plugins-needs-open-audio",
        "!audio" => "plugins-works-only-without-open-audio",
        "karaoke" => "plugins-needs-a-karaoke-line",
        "!karaoke" => "plugins-works-only-on-a-line",
        "translation" => "plugins-needs-translation-mode",
        _ => "plugins-works-only-outside-translation-mode",
    }
}

fn unmet(command: &Command, facts: &ConditionFacts) -> Option<&'static str> {
    failing_condition(&command.when, facts).map(reason)
}

pub(crate) fn command_id(plugin: &str, command: &str) -> String {
    format!("{COMMAND_PREFIX}{plugin}.{command}")
}

fn running_by_name(
    cx: &App,
    is_shown: impl Fn(&PluginRuntimeState, &ManagedPluginSnapshot) -> bool,
) -> Vec<(String, String, Manifest)> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() else {
        return Vec::new();
    };
    let mut plugins = rt.with_state(|st| {
        st.plugins
            .values()
            .filter(|p| is_shown(st, p))
            .map(|p| (p.id.clone(), p.name.clone(), p.manifest.clone()))
            .collect::<Vec<_>>()
    });
    plugins.sort_by_cached_key(|(_, name, _)| name.to_lowercase());
    plugins
}

/// The plugins that are on in the window used last, by name.
fn shown_by_name(cx: &App) -> Vec<(String, String, Manifest)> {
    let window = active_shell_window(cx);
    running_by_name(cx, |st, plugin| st.is_on_in(plugin, window))
}

fn read_command<R>(
    plugin: &str,
    command: &str,
    cx: &App,
    read: impl FnOnce(&ManagedPluginSnapshot, &Command) -> R,
) -> Option<R> {
    let window = active_shell_window(cx);
    cx.try_global::<PluginRuntimeGlobal>()?.with_state(|st| {
        let plugin = st.plugins.get(plugin).filter(|p| st.is_on_in(p, window))?;
        let command = plugin.manifest.commands.iter().find(|c| c.id == command)?;
        Some(read(plugin, command))
    })
}

fn availability(plugin: &str, command: &str, cx: &App) -> CommandAvailability {
    let facts = command_facts(cx);
    match read_command(plugin, command, cx, |_, command| unmet(command, &facts)) {
        None => CommandAvailability::Hidden,
        Some(None) => CommandAvailability::Enabled,
        Some(reason) => CommandAvailability::Disabled(reason),
    }
}

fn started_by(caller: CommandCaller, args: &Value) -> Via {
    match (caller, args["via"].as_str()) {
        (CommandCaller::Api, _) => "api",
        (CommandCaller::User, Some("menu")) => "menu",
        (CommandCaller::User, Some("palette")) => "palette",
        (CommandCaller::User, Some("status")) => "status",
        (CommandCaller::User, _) => "key",
    }
}

/// Runs a command the user chose, or says in a notice why it can't run.
fn run(plugin: &str, command: &str, via: Via, cx: &mut App) -> Result<(), String> {
    let refused = match availability(plugin, command, cx) {
        CommandAvailability::Enabled => {
            match queue_plugin_command(plugin, command, json!({}), via, None, cx) {
                Ok(()) => return Ok(()),
                Err(refusal) => refusal,
            }
        }
        CommandAvailability::Disabled(Some(reason)) => {
            let reason = tr(cx, reason, &[]);
            notice(plugin, ToastLevel::Info, &reason, "", cx);
            return Err(reason);
        }
        _ => RunRefusal::NotRunning,
    };
    let (level, text, detail) = match refused {
        RunRefusal::Held => (
            ToastLevel::Info,
            "plugins-the-plugin-is-stopped-start",
            String::new(),
        ),
        RunRefusal::QueueFull => (
            ToastLevel::Info,
            "plugins-has-too-much-to-do",
            String::new(),
        ),
        RunRefusal::NotRunning => (
            ToastLevel::Error,
            "plugins-the-plugin-isn-t-running",
            plugin_load_error(plugin, cx),
        ),
    };
    let text = tr(cx, text, &[]);
    notice(plugin, level, &text, &detail, cx);
    Err(text)
}

/// Why an AI tool of a plugin didn't start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiToolRefusal {
    /// The plugin is off, or no longer has the tool.
    NotOn,
    /// What the command needs, in the user's language.
    Unmet(String),
    Run(RunRefusal),
}

/// Runs a command the plugin declares as an AI tool. With `reads_only` the plugin can change nothing meanwhile.
pub fn run_ai_tool(
    plugin: &str,
    command: &str,
    args: Value,
    reads_only: bool,
    done: CommandDone,
    cx: &mut App,
) -> Result<(), AiToolRefusal> {
    let facts = command_facts(cx);
    let unmet = read_command(plugin, command, cx, |plugin, command| {
        let mut tools = plugin.manifest.ai_tools.iter();
        tools
            .any(|tool| tool.command == command.id)
            .then(|| unmet(command, &facts))
    });
    match unmet.flatten() {
        None => return Err(AiToolRefusal::NotOn),
        Some(Some(reason)) => return Err(AiToolRefusal::Unmet(tr(cx, reason, &[]))),
        Some(None) => {}
    }
    let queued = if reads_only {
        queue_read_tool(plugin, command, args, done, cx)
    } else {
        queue_plugin_command(plugin, command, args, "ai", Some(done), cx)
    };
    queued.map_err(AiToolRefusal::Run)
}

/// The commands of the plugins that are on, by plugin name, without those a plugin keeps out of the palette.
pub fn palette_commands(cx: &App) -> Vec<PluginPaletteCommand> {
    let facts = command_facts(cx);
    shown_by_name(cx)
        .iter()
        .flat_map(|(plugin, name, manifest)| {
            let listed = manifest.commands.iter().filter(|c| c.palette);
            listed.map(move |command| PluginPaletteCommand {
                id: command_id(plugin, &command.id),
                title: command.title.clone(),
                plugin_name: name.clone(),
                description: command.description.clone(),
                icon: plugin_icon_role(plugin, &command.icon),
                unavailable: unmet(command, &facts).map(|reason| tr(cx, reason, &[])),
            })
        })
        .collect()
}

/// Runs the palette command with this [`PluginPaletteCommand::id`]. The user already saw a returned reason.
pub fn run_palette_command(id: &str, cx: &mut App) -> Result<(), String> {
    let found = shown_by_name(cx)
        .into_iter()
        .find_map(|(plugin, _, manifest)| {
            let mut commands = manifest.commands.into_iter();
            let command = commands.find(|c| command_id(&plugin, &c.id) == id)?;
            Some((plugin, command.id))
        });
    let Some((plugin, command)) = found else {
        return Err(tr(cx, "plugins-the-plugin-isn-t-running", &[]));
    };
    run(&plugin, &command, "palette", cx)
}

/// The commands `plugin` can take now; none while it is off, stopped by the user or not loaded.
pub fn api_commands(plugin: &str, facts: &ConditionFacts, cx: &App) -> Vec<PluginApiCommand> {
    if !takes_commands(plugin, cx) {
        return Vec::new();
    }
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() else {
        return Vec::new();
    };
    let commands = rt.with_state(|st| {
        let plugin = st.plugins.get(plugin).filter(|p| st.runs(p));
        plugin.map_or_else(Vec::new, |p| p.manifest.commands.clone())
    });
    commands
        .into_iter()
        .map(|command| PluginApiCommand {
            unavailable: unmet(&command, facts).map(|reason| tr(cx, reason, &[])),
            id: command.id,
            title: command.title,
        })
        .collect()
}

fn row(plugin: &str, command: &Command) -> LiteralMenuItem {
    let title = command.title.replace('&', "&&");
    MenuItem::literal(command_id(plugin, &command.id), title)
        .args(json!({"via": "menu"}))
        .closes_menu()
}

fn placed_rows(plugins: &[(String, String, Manifest)], location: MenuLocation) -> Vec<MenuItem> {
    let mut rows = Vec::new();
    let mut group = None;
    for (plugin, name, manifest) in plugins {
        for placed in manifest.menus.iter().filter(|m| m.location == location) {
            let Some(command) = manifest.commands.iter().find(|c| c.id == placed.command) else {
                continue;
            };
            if group.replace((plugin, &placed.group)) != Some((plugin, &placed.group)) {
                rows.push(MenuItem::Separator);
            }
            let row = row(plugin, command).help(name.clone());
            let icon = plugin_icon_role(plugin, &command.icon);
            rows.push(if icon.is_empty() { row } else { row.icon(icon) }.into());
        }
    }
    rows
}

fn submenus(plugins: &[(String, String, Manifest)]) -> Vec<MenuItem> {
    plugins
        .iter()
        .filter(|(_, _, manifest)| !manifest.commands.is_empty())
        .map(|(plugin, name, manifest)| {
            let commands = manifest.commands.iter();
            MenuItem::submenu(
                format!("pluginCommandMenu_{plugin}"),
                name.replace('&', "&&"),
                commands.map(|c| row(plugin, c).into()).collect(),
            )
        })
        .collect()
}

/// Registers the commands of the running plugins, removes stale ones, and updates menus.
pub(crate) fn refresh_plugin_commands(cx: &mut App) {
    if !cx.has_global::<PluginRuntimeGlobal>() {
        return;
    }
    let running = running_by_name(cx, PluginRuntimeState::runs);
    let active: BTreeSet<String> = running
        .iter()
        .flat_map(|(plugin, _, manifest)| {
            manifest
                .commands
                .iter()
                .map(|command| command_id(plugin, &command.id))
        })
        .collect();
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            let stale: Vec<String> = registry
                .command_ids()
                .iter()
                .filter(|id| id.starts_with(COMMAND_PREFIX) && !active.contains(*id))
                .cloned()
                .collect();
            for id in stale {
                registry.unregister(&id);
            }
            for (plugin, _, manifest) in &running {
                for command in &manifest.commands {
                    register(registry, plugin, &command.id);
                }
            }
        });
    }
    let plugins = shown_by_name(cx);
    for (location, menu) in MENUS {
        let mut rows = placed_rows(&plugins, location);
        if location == MenuLocation::MenuBar {
            let sub = submenus(&plugins);
            if !sub.is_empty() {
                rows.push(MenuItem::Separator);
                rows.extend(sub);
            }
        }
        MenuContributions::set(cx, menu, MENU_SECTION, rows);
    }
}

fn register(registry: &mut CommandRegistry, plugin: &str, command: &str) {
    let id = command_id(plugin, command);
    if registry.has_handler(&id) {
        return;
    }
    let (owner, name) = (plugin.to_owned(), command.to_owned());
    registry.register_handler(&id, move |args, _, cx| {
        let via = started_by(CommandCaller::current(cx), args);
        run(&owner, &name, via, cx)
            .map(|()| Value::Null)
            .map_err(CommandError::Execution)
    });
    let (owner, name) = (plugin.to_owned(), command.to_owned());
    registry.set_availability(&id, move |cx| availability(&owner, &name, cx));
}

#[cfg(test)]
mod tests {
    use hikari_i18n::I18n;
    use hikari_plugin_protocol::manifest::MenuPlacement;

    use super::*;

    fn command(when: Vec<String>) -> Command {
        Command {
            id: "go".to_owned(),
            title: "Go".to_owned(),
            icon: String::new(),
            when,
            description: String::new(),
            palette: true,
        }
    }

    #[test]
    fn an_api_caller_cant_pass_for_the_user() {
        let claimed = json!({"via": "menu"});
        assert_eq!(started_by(CommandCaller::Api, &claimed), "api");
        assert_eq!(started_by(CommandCaller::User, &claimed), "menu");
        assert_eq!(started_by(CommandCaller::User, &Value::Null), "key");
    }

    #[test]
    fn a_command_that_cant_run_says_what_it_needs() {
        let everything = ConditionFacts {
            document: true,
            selected_lines: 2,
            video: true,
            audio: true,
            karaoke: true,
            translation: true,
        };
        let nothing = ConditionFacts::default();
        let i18n = I18n::bundled();
        let mut said = std::collections::BTreeSet::new();
        for name in [
            "document",
            "selection",
            "multipleLines",
            "video",
            "audio",
            "karaoke",
            "translation",
        ] {
            for (when, facts) in [
                (name.to_owned(), &nothing),
                (format!("!{name}"), &everything),
            ] {
                let needed = unmet(&command(vec![when]), facts).unwrap();
                said.insert(i18n.try_get(needed).unwrap());
            }
        }
        assert_eq!(said.len(), 14);
    }

    #[test]
    fn a_menu_separates_plugins_and_groups() {
        let manifest = |groups: &[&str]| Manifest {
            commands: vec![command(Vec::new())],
            menus: groups
                .iter()
                .map(|group| MenuPlacement {
                    command: "go".to_owned(),
                    location: MenuLocation::Grid,
                    group: (*group).to_owned(),
                })
                .collect(),
            ..Default::default()
        };
        let plugins = [
            ("a".to_owned(), "A".to_owned(), manifest(&["x", "x", "y"])),
            ("b".to_owned(), "B".to_owned(), manifest(&["y"])),
        ];
        let shape: String = placed_rows(&plugins, MenuLocation::Grid)
            .iter()
            .map(|row| {
                if *row == MenuItem::Separator {
                    '-'
                } else {
                    'r'
                }
            })
            .collect();
        assert_eq!(shape, "-rr-r-r");
    }
}
