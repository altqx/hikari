use std::collections::{BTreeMap, BTreeSet};

use crate::accel::{
    accel_of_portable, display_shortcut, parse_legacy_script_hotkeys, qt_keys_of_accel, same_chord,
};
use crate::ids::{HotkeyWindow, hotkey_actions, hotkey_name, is_plugin_command, is_retired_hotkey};
use crate::list::natural_cmp;
use crate::map::HotkeyMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CustomShortcutKind {
    Macro,
    Plugin,
}

impl CustomShortcutKind {
    pub fn of_symbol(symbol: &str) -> Self {
        if is_plugin_command(symbol) {
            Self::Plugin
        } else {
            Self::Macro
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredPluginCommand {
    pub id: String,
    pub title: String,
    pub plugin_name: String,
    pub default_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredMacroCommand {
    pub id: String,
    pub title: String,
    pub script_name: String,
    pub script_sha256: String,
}

/// Why a saved macro shortcut runs nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroProblem {
    NotAMacro,
    MissingScript,
    SeveralScripts,
    NoSuchMacro,
    Changed,
}

impl MacroProblem {
    pub const fn ftl_id(self) -> &'static str {
        match self {
            Self::NotAMacro => "automation-not-a-macro-shortcut",
            Self::MissingScript => "automation-no-loaded-script-has-this",
            Self::SeveralScripts => "automation-several-loaded-scripts-have-this-0670bcf4",
            Self::NoSuchMacro => "automation-the-script-has-no-such",
            Self::Changed => "automation-the-script-or-its-macro",
        }
    }
}

/// A macro whose saved shortcut runs nothing, with the macro a new shortcut would be saved for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableMacro {
    pub problem: MacroProblem,
    pub current: Option<RegisteredMacroCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScriptBinding {
    pub id: String,
    pub window: HotkeyWindow,
    pub shortcut: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptCommandEntry {
    pub id: String,
    pub kind: CustomShortcutKind,
    pub title: String,
    pub group_label: String,
    pub window: HotkeyWindow,
    pub accel: String,
    pub display_shortcut: String,
    pub allows_window_choice: bool,
    pub missing: bool,
    pub taken_default: Option<TakenDefault>,
}

/// The keys a plugin command asks for, which `owner` already uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenDefault {
    pub keys: String,
    pub owner: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandsByKind {
    pub hotkeys: Vec<String>,
    pub macros: Vec<String>,
    pub plugin_commands: Vec<String>,
}

/// What importing the script shortcuts of a legacy `Hotkeys.txt` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyScriptImport {
    pub added: usize,
    /// Scripts that already had keys, which stay.
    pub kept: usize,
    /// `name (keys)` of the scripts whose keys another script has.
    pub skipped: Vec<String>,
}

/// Shared L0 registry for macro and plugin shortcuts, default-key conflict checks, and clear tombstones.
#[derive(Debug, Clone, Default)]
pub struct ScriptShortcutRegistry {
    plugins: BTreeMap<String, RegisteredPluginCommand>,
    macros: BTreeMap<String, RegisteredMacroCommand>,
    unusable: BTreeMap<String, UnusableMacro>,
    saved: BTreeMap<String, SavedScriptBinding>,
    active: BTreeMap<String, (HotkeyWindow, String)>,
    taken_defaults: BTreeMap<String, TakenDefault>,
}

impl ScriptShortcutRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_plugin_command(&mut self, cmd: RegisteredPluginCommand) {
        self.plugins.insert(cmd.id.clone(), cmd);
    }

    pub fn unregister_plugin_commands(&mut self, plugin_prefix: &str) {
        self.plugins.retain(|id, _| !id.starts_with(plugin_prefix));
        self.active.retain(|id, _| !id.starts_with(plugin_prefix));
        self.taken_defaults
            .retain(|id, _| !id.starts_with(plugin_prefix));
    }

    pub fn register_macro(&mut self, cmd: RegisteredMacroCommand) {
        self.macros.insert(cmd.id.clone(), cmd);
    }

    /// Replaces the loaded macros and the unusable saved ones; `false` when nothing changed.
    pub fn set_macros(
        &mut self,
        macros: impl IntoIterator<Item = RegisteredMacroCommand>,
        unusable: BTreeMap<String, UnusableMacro>,
    ) -> bool {
        let macros = macros.into_iter().map(|m| (m.id.clone(), m)).collect();
        let changed = self.macros != macros || self.unusable != unusable;
        self.macros = macros;
        self.unusable = unusable;
        changed
    }

    /// The loaded macro that a shortcut saved for `id` now would run.
    pub fn macro_command(&self, id: &str) -> Option<&RegisteredMacroCommand> {
        let held_back = || self.unusable.get(id)?.current.as_ref();
        self.macros.get(id).or_else(held_back)
    }

    /// Why the saved shortcut of macro `id` runs nothing; `None` when it works or none is saved.
    pub fn macro_problem(&self, id: &str) -> Option<MacroProblem> {
        if is_plugin_command(id) || self.macros.contains_key(id) || !self.saved.contains_key(id) {
            return None;
        }
        let known = self.unusable.get(id).map(|unusable| unusable.problem);
        Some(known.unwrap_or(MacroProblem::MissingScript))
    }

    pub fn title_of(&self, id: &str) -> Option<&str> {
        let title = self.macros.get(id).map(|m| &m.title);
        title
            .or_else(|| self.plugins.get(id).map(|p| &p.title))
            .map(String::as_str)
    }

    pub fn unregister_macro(&mut self, id: &str) {
        self.macros.remove(id);
        self.active.remove(id);
    }

    /// Loads saved `automation.hotkeys` entries (including empty-shortcut clear tombstones).
    pub fn load_saved(&mut self, saved: &[SavedScriptBinding]) {
        self.saved.clear();
        for entry in saved {
            self.saved.insert(entry.id.clone(), entry.clone());
        }
    }

    pub fn saved_bindings(&self) -> Vec<SavedScriptBinding> {
        self.saved.values().cloned().collect()
    }

    /// Sets an explicit user binding for a macro or plugin command.
    pub fn set_keys(&mut self, id: &str, window: HotkeyWindow, shortcut: &str) {
        let effective_window = if is_plugin_command(id) {
            HotkeyWindow::Global
        } else {
            window
        };
        let normalized = normalize_shortcut(shortcut);
        self.saved.insert(
            id.to_owned(),
            SavedScriptBinding {
                id: id.to_owned(),
                window: effective_window,
                shortcut: normalized,
            },
        );
    }

    /// Adds the script shortcuts of the legacy `Hotkeys.txt` text `text` that are free.
    pub fn import_legacy(&mut self, text: &str) -> LegacyScriptImport {
        let mut done = LegacyScriptImport::default();
        for binding in parse_legacy_script_hotkeys(text) {
            let name = binding.legacy_name;
            if self
                .saved
                .get(&name)
                .is_some_and(|s| !s.shortcut.is_empty())
            {
                done.kept += 1;
                continue;
            }
            let accel = normalize_shortcut(&binding.keys);
            if accel.is_empty() {
                continue;
            }
            let mut saved = self.saved.values();
            if saved.any(|s| same_chord(&normalize_shortcut(&s.shortcut), &accel)) {
                done.skipped.push(format!("{name} ({})", binding.keys));
                continue;
            }
            self.set_keys(&name, HotkeyWindow::Global, &accel);
            done.added += 1;
        }
        done
    }

    /// Clears `id`. A plugin command keeps an empty-shortcut tombstone, so its default stays cleared across reloads.
    pub fn clear_keys(&mut self, id: &str) {
        if !is_plugin_command(id) {
            self.saved.remove(id);
            return;
        }
        self.saved.insert(
            id.to_owned(),
            SavedScriptBinding {
                id: id.to_owned(),
                window: HotkeyWindow::Global,
                shortcut: String::new(),
            },
        );
    }

    /// Recomputes active bindings and `taken_defaults` against `built_ins` without mutating `saved`.
    pub fn resolve(&mut self, built_ins: &HotkeyMap) {
        self.active.clear();
        self.taken_defaults.clear();

        let mut taken: Vec<(String, String)> = Vec::new();
        for (key, hotkey) in built_ins {
            if !hotkey.accel.is_empty() {
                let owner = hotkey_name(key.id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| hotkey.name.clone());
                taken.push((hotkey.accel.clone(), owner));
            }
        }

        for (id, saved) in &self.saved {
            let is_registered = self.plugins.contains_key(id) || self.macros.contains_key(id);
            if !is_registered || saved.shortcut.is_empty() {
                continue;
            }
            let accel = normalize_shortcut(&saved.shortcut);
            let owner = self
                .plugins
                .get(id)
                .map(|p| p.title.clone())
                .or_else(|| self.macros.get(id).map(|m| m.title.clone()))
                .unwrap_or_else(|| id.clone());
            self.active
                .insert(id.clone(), (saved.window, accel.clone()));
            taken.push((accel, owner));
        }

        for (id, plugin) in &self.plugins {
            if self.saved.contains_key(id) {
                continue;
            }
            let Some(default_raw) = plugin.default_key.as_deref() else {
                continue;
            };
            let default_accel = normalize_shortcut(default_raw);
            if default_accel.is_empty() {
                continue;
            }
            if let Some((_, owner)) = taken
                .iter()
                .find(|(accel, _)| same_chord(accel, &default_accel))
            {
                let taken = TakenDefault {
                    keys: display_shortcut(&default_accel),
                    owner: owner.clone(),
                };
                self.taken_defaults.insert(id.clone(), taken);
                continue;
            }
            self.active
                .insert(id.clone(), (HotkeyWindow::Global, default_accel.clone()));
            taken.push((default_accel, plugin.plugin_name.clone()));
        }
    }

    pub fn active_shortcut(&self, id: &str) -> Option<(HotkeyWindow, &str)> {
        self.active.get(id).map(|(w, accel)| (*w, accel.as_str()))
    }

    pub fn active_bindings(&self) -> &BTreeMap<String, (HotkeyWindow, String)> {
        &self.active
    }

    pub fn taken_defaults(&self) -> &BTreeMap<String, TakenDefault> {
        &self.taken_defaults
    }

    /// Lists all registered macro and plugin commands plus saved bindings for disabled/uninstalled plugins.
    pub fn entries(&self) -> Vec<ScriptCommandEntry> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();

        for (id, cmd) in &self.macros {
            seen.insert(id.clone());
            let (window, accel) = self
                .active
                .get(id)
                .cloned()
                .unwrap_or((HotkeyWindow::Global, String::new()));
            let display = display_shortcut(&accel);
            out.push(ScriptCommandEntry {
                id: id.clone(),
                kind: CustomShortcutKind::Macro,
                title: cmd.title.clone(),
                group_label: cmd.script_name.clone(),
                window,
                accel,
                display_shortcut: display,
                allows_window_choice: true,
                missing: false,
                taken_default: None,
            });
        }

        for (id, cmd) in &self.plugins {
            seen.insert(id.clone());
            let accel = self
                .active
                .get(id)
                .map(|(_, a)| a.clone())
                .unwrap_or_default();
            let display = display_shortcut(&accel);
            out.push(ScriptCommandEntry {
                id: id.clone(),
                kind: CustomShortcutKind::Plugin,
                title: cmd.title.clone(),
                group_label: cmd.plugin_name.clone(),
                window: HotkeyWindow::Global,
                accel,
                display_shortcut: display,
                allows_window_choice: false,
                missing: false,
                taken_default: self.taken_defaults.get(id).cloned(),
            });
        }

        for (id, saved) in &self.saved {
            if seen.contains(id) || !is_plugin_command(id) {
                continue;
            }
            let accel = normalize_shortcut(&saved.shortcut);
            let display = display_shortcut(&accel);
            out.push(ScriptCommandEntry {
                id: id.clone(),
                kind: CustomShortcutKind::Plugin,
                title: id.clone(),
                group_label: String::new(),
                window: HotkeyWindow::Global,
                accel,
                display_shortcut: display,
                allows_window_choice: false,
                missing: true,
                taken_default: None,
            });
        }

        out.sort_by(|a, b| natural_cmp(&a.title, &b.title).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// Returns built-in hotkeys, registered macros, and registered plugin commands partitioned by kind.
    pub fn commands_by_kind(&self) -> CommandsByKind {
        let hotkeys = hotkey_actions()
            .iter()
            .filter(|a| !is_retired_hotkey(a.id) && hotkey_name(a.id).is_some())
            .map(|a| a.symbol.to_owned())
            .collect();
        let macros = self.macros.keys().cloned().collect();
        let plugin_commands = self.plugins.keys().cloned().collect();
        CommandsByKind {
            hotkeys,
            macros,
            plugin_commands,
        }
    }
}

fn normalize_shortcut(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains('+') && !trimmed.contains("Num ") {
        accel_of_portable(trimmed)
    } else if !qt_keys_of_accel(trimmed).is_empty() {
        trimmed.to_owned()
    } else {
        accel_of_portable(trimmed)
    }
}
