use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use hikari_automation::{
    AliasProblem, AutomationRegistry, MacroBinding, MacroIdentity, alias_of_legacy_name,
    parse_legacy_script_hotkeys, portable_keys, script_file_name,
};
use hikari_hotkeys::{
    HotkeyWindow, RegisteredMacroCommand, SavedScriptBinding, ScriptShortcutRegistry,
    accel_of_portable, display_shortcut, hotkey_actions, hotkey_name, is_retired_hotkey,
    legacy_name_of, main_default_hotkeys, same_chord,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{AutomationHotkey, MemoryStorage, Settings, SettingsStorage, ids};
use hikari_shell::Keymap;

thread_local! {
    static HOTKEYS_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

fn macro_legacy_name(m: &MacroIdentity) -> String {
    legacy_name_of(script_file_name(&m.script_path), m.ordinal)
}

fn tr(id: &str) -> String {
    HOTKEYS_I18N.with(|cell| cell.get_or_init(I18n::bundled).get(id).into_owned())
}

fn tr_2(id: &str, arg1: &str, arg2: &str) -> String {
    HOTKEYS_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        i18n.format(id, &args)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedMacroHotkeyRecord {
    pub legacy_name: String,
    pub keys: String,
    pub macro_name: String,
    pub script_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingMacroHotkey {
    pub legacy_name: String,
    pub keys: String,
    pub problem: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroSettingsRow {
    pub legacy_name: String,
    pub row_key: String,
    pub script: String,
    pub macro_name: String,
    pub accel: String,
    pub assignable: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConflictInfo {
    pub holders: Vec<String>,
    pub blocked_by_close_window: bool,
    pub warning: String,
}

fn problem_text(problem: AliasProblem) -> String {
    match problem {
        AliasProblem::MissingScript => tr("automation-no-loaded-script-has-this"),
        AliasProblem::BasenameCollision => {
            tr("automation-several-loaded-scripts-have-this-0670bcf4")
        }
        AliasProblem::OrdinalOutOfRange => tr("automation-the-script-has-no-such"),
        AliasProblem::RegistrationChanged => tr("automation-the-script-or-its-macro"),
        AliasProblem::MalformedAlias => tr("automation-not-a-macro-shortcut"),
    }
}

fn parse_saved_row(row: &str) -> Option<SavedMacroHotkeyRecord> {
    let mut parts = row.split('\t');
    let legacy_name = parts.next()?.to_owned();
    let keys = parts.next().unwrap_or_default().to_owned();
    let macro_name = parts.next().unwrap_or_default().to_owned();
    let script_sha256 = parts.next().unwrap_or_default().to_owned();
    if legacy_name.is_empty() {
        return None;
    }
    Some(SavedMacroHotkeyRecord {
        legacy_name,
        keys,
        macro_name,
        script_sha256,
    })
}

fn encode_saved_row(record: &SavedMacroHotkeyRecord) -> String {
    format!(
        "{}\t{}\t{}\t{}",
        record.legacy_name, record.keys, record.macro_name, record.script_sha256
    )
}

fn is_close_window_chord(accel: &str) -> bool {
    accel.eq_ignore_ascii_case("Alt-F4") || accel.eq_ignore_ascii_case("Alt+F4")
}

/// Manages Automation macro shortcuts on top of `hikari-hotkeys::ScriptShortcutRegistry` and `hikari-shell::Keymap`.
pub struct AutomationHotkeysController<S: SettingsStorage = MemoryStorage> {
    settings: Settings<S>,
    registry: AutomationRegistry,
    script_registry: ScriptShortcutRegistry,
    keymap: Keymap,
    saved: BTreeMap<String, SavedMacroHotkeyRecord>,
    active_shortcuts: BTreeMap<String, (MacroIdentity, String)>,
    missing: Vec<MissingMacroHotkey>,
    committed_count: usize,
    options_draft: Option<BTreeMap<String, String>>,
    options_search: String,
}

impl Default for AutomationHotkeysController<MemoryStorage> {
    fn default() -> Self {
        Self::new(Settings::new(MemoryStorage::default()))
    }
}

impl<S: SettingsStorage> AutomationHotkeysController<S> {
    pub fn new(settings: Settings<S>) -> Self {
        let mut this = Self {
            settings,
            registry: AutomationRegistry::new(),
            script_registry: ScriptShortcutRegistry::new(),
            keymap: Keymap::with_defaults(),
            saved: BTreeMap::new(),
            active_shortcuts: BTreeMap::new(),
            missing: Vec::new(),
            committed_count: 0,
            options_draft: None,
            options_search: String::new(),
        };
        this.load_from_settings();
        this
    }

    pub fn settings(&self) -> &Settings<S> {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings<S> {
        &mut self.settings
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn script_registry(&self) -> &ScriptShortcutRegistry {
        &self.script_registry
    }

    pub fn committed_count(&self) -> usize {
        self.committed_count
    }

    pub fn load_from_settings(&mut self) {
        self.saved.clear();
        for row in self.settings.list(ids::SHORTCUTS_AUTOMATION_MACROS) {
            if let Some(rec) = parse_saved_row(&row) {
                self.saved.insert(rec.legacy_name.clone(), rec);
            }
        }
        self.recompute();
    }

    pub fn save(&mut self) {
        let rows: Vec<String> = self.saved.values().map(encode_saved_row).collect();
        let _ = self.settings.set(ids::SHORTCUTS_AUTOMATION_MACROS, rows);
    }

    pub fn set_registry(&mut self, registry: AutomationRegistry) {
        self.registry = registry;
        self.recompute();
    }

    pub fn keys_of(&self, legacy_name: &str) -> String {
        self.active_shortcuts
            .get(legacy_name)
            .map(|(_, portable)| portable.clone())
            .unwrap_or_default()
    }

    pub fn shortcuts(&self) -> &BTreeMap<String, (MacroIdentity, String)> {
        &self.active_shortcuts
    }

    pub fn missing(&self) -> &[MissingMacroHotkey] {
        &self.missing
    }

    pub fn unbound_macros(&self) -> Vec<MacroIdentity> {
        self.registry
            .macros()
            .into_iter()
            .filter(|m| {
                let legacy = macro_legacy_name(m);
                !self.active_shortcuts.contains_key(&legacy)
            })
            .collect()
    }

    pub fn replace_committed(&mut self, bindings: &[(&str, &str)]) {
        self.saved.clear();
        for (legacy_name, keys) in bindings {
            let mut rec = SavedMacroHotkeyRecord {
                legacy_name: (*legacy_name).to_owned(),
                keys: (*keys).to_owned(),
                macro_name: String::new(),
                script_sha256: String::new(),
            };
            if let Some(alias) = alias_of_legacy_name(legacy_name)
                && let Some(id) = self.registry.resolve(&alias, None).identity
            {
                rec.macro_name = id.name;
                rec.script_sha256 = id.script_sha256;
            }
            self.saved.insert(rec.legacy_name.clone(), rec);
        }
        self.recompute();
    }

    pub fn check_conflict(&self, legacy_name: &str, accel: &str) -> HotkeyConflictInfo {
        let normalized_accel = accel_of_portable(accel);
        let portable = display_shortcut(&normalized_accel);
        if is_close_window_chord(&normalized_accel) {
            let mut holders = vec!["Close Window".to_owned()];
            for h in self.holders_of(&normalized_accel, Some(legacy_name)) {
                if !holders.contains(&h) {
                    holders.push(h);
                }
            }
            return HotkeyConflictInfo {
                holders,
                blocked_by_close_window: true,
                warning: tr_2(
                    "automation-also-uses-and-takes-it",
                    "Close Window",
                    &portable,
                ),
            };
        }
        let holders = self.holders_of(&normalized_accel, Some(legacy_name));
        HotkeyConflictInfo {
            holders,
            blocked_by_close_window: false,
            warning: String::new(),
        }
    }

    pub fn holders_of(&self, accel: &str, exclude_legacy: Option<&str>) -> Vec<String> {
        let target_accel = accel_of_portable(accel);
        let mut out = Vec::new();

        for def in main_default_hotkeys() {
            if is_retired_hotkey(def.id) {
                continue;
            }
            if same_chord(def.accel, &target_accel)
                && let Some(name) = hotkey_name(def.id)
                && !out.iter().any(|h| h == name)
            {
                out.push(name.to_owned());
            }
        }

        for (legacy, (identity, keys)) in &self.active_shortcuts {
            if exclude_legacy == Some(legacy.as_str()) {
                continue;
            }
            let existing_accel = accel_of_portable(keys);
            if same_chord(&existing_accel, &target_accel)
                && !out.iter().any(|h| h == &identity.name)
            {
                out.push(identity.name.clone());
            }
        }
        out
    }

    pub fn global_holder(&self, portable: &str) -> String {
        let accel = accel_of_portable(portable);
        for def in main_default_hotkeys() {
            if is_retired_hotkey(def.id) {
                continue;
            }
            if same_chord(def.accel, &accel)
                && let Some(name) = hotkey_name(def.id)
            {
                return name.to_owned();
            }
        }
        String::new()
    }

    /// Maps `legacy_name` to `accel`. When `replace_existing` is true, conflicting macro shortcuts are cleared.
    pub fn map_macro(
        &mut self,
        legacy_name: &str,
        accel: &str,
        replace_existing: bool,
    ) -> HotkeyConflictInfo {
        let normalized_accel = accel_of_portable(accel);
        let portable = display_shortcut(&normalized_accel);
        let conflict = self.check_conflict(legacy_name, &normalized_accel);

        if let Some(alias) = alias_of_legacy_name(legacy_name) {
            let res = self.registry.resolve(&alias, None);
            if res.problem == Some(AliasProblem::BasenameCollision) {
                return conflict;
            }
            let Some(identity) = res.identity else {
                return conflict;
            };

            let already_same = self
                .active_shortcuts
                .get(legacy_name)
                .is_some_and(|(_, existing)| existing == &portable);
            if already_same {
                return conflict;
            }

            if replace_existing {
                let to_clear: Vec<String> = self
                    .active_shortcuts
                    .iter()
                    .filter(|(other, (_, k))| {
                        other.as_str() != legacy_name && accel_of_portable(k) == normalized_accel
                    })
                    .map(|(other, _)| other.clone())
                    .collect();
                for other in to_clear {
                    self.saved.remove(&other);
                }
            }

            self.saved.insert(
                legacy_name.to_owned(),
                SavedMacroHotkeyRecord {
                    legacy_name: legacy_name.to_owned(),
                    keys: portable,
                    macro_name: identity.name,
                    script_sha256: identity.script_sha256,
                },
            );
            self.committed_count += 1;
            self.save();
            self.recompute();
        }
        conflict
    }

    pub fn clear_keys(&mut self, legacy_name: &str) {
        if self.saved.remove(legacy_name).is_some() {
            self.committed_count += 1;
            self.save();
            self.recompute();
        }
    }

    /// Resolves a pressed shortcut to the matching active macro identity.
    pub fn resolve_macro_for_accel(&self, accel: &str) -> Option<&MacroIdentity> {
        let target_accel = accel_of_portable(accel);
        for (identity, keys) in self.active_shortcuts.values() {
            let existing = accel_of_portable(keys);
            if same_chord(&existing, &target_accel) {
                return Some(identity);
            }
        }
        None
    }

    pub fn begin_options(&mut self) {
        let mut draft = BTreeMap::new();
        for (legacy, (_, keys)) in &self.active_shortcuts {
            draft.insert(legacy.clone(), accel_of_portable(keys));
        }
        for m in &self.missing {
            draft.insert(m.legacy_name.clone(), accel_of_portable(&m.keys));
        }
        self.options_draft = Some(draft);
        self.options_search.clear();
    }

    pub fn set_options_search(&mut self, query: impl Into<String>) {
        self.options_search = query.into();
    }

    pub fn options_map(&mut self, legacy_name: &str, accel: &str) {
        if let Some(alias) = alias_of_legacy_name(legacy_name)
            && self.registry.resolve(&alias, None).problem == Some(AliasProblem::BasenameCollision)
        {
            return;
        }
        if let Some(draft) = &mut self.options_draft {
            draft.insert(legacy_name.to_owned(), accel_of_portable(accel));
        }
    }

    pub fn options_reset_defaults(&mut self) {
        if let Some(draft) = &mut self.options_draft {
            draft.clear();
        }
    }

    pub fn commit_options(&mut self) {
        let Some(draft) = self.options_draft.take() else {
            return;
        };
        let mut next_saved = BTreeMap::new();
        for (legacy_name, accel) in draft {
            if accel.is_empty() {
                continue;
            }
            let portable = display_shortcut(&accel);
            let mut rec = SavedMacroHotkeyRecord {
                legacy_name: legacy_name.clone(),
                keys: portable,
                macro_name: String::new(),
                script_sha256: String::new(),
            };
            if let Some(alias) = alias_of_legacy_name(&legacy_name)
                && let Some(id) = self.registry.resolve(&alias, None).identity
            {
                rec.macro_name = id.name;
                rec.script_sha256 = id.script_sha256;
            }
            next_saved.insert(legacy_name, rec);
        }
        self.saved = next_saved;
        self.committed_count += 1;
        self.save();
        self.recompute();
    }

    /// Builds the live Settings -> Hotkeys rows for loaded and saved macros (updating as scripts load/unload).
    pub fn options_rows(&self) -> Vec<MacroSettingsRow> {
        let draft = self.options_draft.as_ref();
        let needle = self.options_search.trim().to_lowercase();
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();

        for identity in self.registry.macros() {
            let alias = identity.legacy_alias();
            let legacy_name = macro_legacy_name(&identity);
            let resolution = self.registry.resolve(&alias, None);
            let ambiguous = resolution.problem == Some(AliasProblem::BasenameCollision);
            let accel = if ambiguous {
                String::new()
            } else if let Some(d) = draft {
                d.get(&legacy_name).cloned().unwrap_or_default()
            } else {
                self.active_shortcuts
                    .get(&legacy_name)
                    .map(|(_, k)| accel_of_portable(k))
                    .unwrap_or_default()
            };
            let note = if ambiguous {
                tr("automation-several-loaded-scripts-have-this-954b2f58")
            } else {
                String::new()
            };
            let row = MacroSettingsRow {
                row_key: format!("Global {legacy_name}"),
                legacy_name: legacy_name.clone(),
                script: identity.script_path.clone(),
                macro_name: identity.name.clone(),
                accel,
                assignable: !ambiguous,
                note,
            };
            seen.insert(legacy_name);
            if matches_search(&row, &needle) {
                rows.push(row);
            }
        }

        for m in &self.missing {
            if seen.contains(&m.legacy_name) {
                continue;
            }
            let accel = draft
                .and_then(|d| d.get(&m.legacy_name).cloned())
                .unwrap_or_else(|| accel_of_portable(&m.keys));
            let row = MacroSettingsRow {
                row_key: format!("Global {}", m.legacy_name),
                legacy_name: m.legacy_name.clone(),
                script: String::new(),
                macro_name: m.legacy_name.clone(),
                accel,
                assignable: true,
                note: m.problem.clone(),
            };
            if matches_search(&row, &needle) {
                rows.push(row);
            }
        }

        rows
    }

    /// Imports legacy Aegisub/HikariSub script hotkeys from INI text, adding only chords not already taken.
    pub fn import_legacy_script_hotkeys(&mut self, ini_text: &str) -> Vec<MacroBinding> {
        let parsed = parse_legacy_script_hotkeys(ini_text);
        let mut imported = Vec::new();
        for binding in parsed {
            let retired_window = hotkey_actions()
                .iter()
                .any(|a| is_retired_hotkey(a.id) && a.symbol == binding.legacy_name);
            if retired_window || binding.legacy_name.starts_with("Audio ") {
                continue;
            }
            let portable = portable_keys(&binding.keys);
            if portable.is_empty() {
                continue;
            }
            let accel = accel_of_portable(&portable);
            if !self.holders_of(&accel, None).is_empty()
                || is_close_window_chord(&accel)
                || self.saved.contains_key(&binding.legacy_name)
            {
                continue;
            }
            let mut rec = SavedMacroHotkeyRecord {
                legacy_name: binding.legacy_name.clone(),
                keys: portable,
                macro_name: binding.macro_name.clone(),
                script_sha256: binding.script_sha256.clone(),
            };
            if let Some(alias) = alias_of_legacy_name(&binding.legacy_name)
                && let Some(id) = self.registry.resolve(&alias, None).identity
            {
                rec.macro_name = id.name;
                rec.script_sha256 = id.script_sha256;
            }
            self.saved.insert(rec.legacy_name.clone(), rec);
            imported.push(binding);
        }
        if !imported.is_empty() {
            self.save();
            self.recompute();
        }
        imported
    }

    /// Drops retired `Window`/`Audio` hotkeys from a raw binding list.
    pub fn drop_retired_bindings(bindings: Vec<(i32, String)>) -> Vec<(i32, String)> {
        bindings
            .into_iter()
            .filter(|(id, _)| !is_retired_hotkey(*id))
            .collect()
    }

    fn recompute(&mut self) {
        self.active_shortcuts.clear();
        self.missing.clear();
        self.script_registry = ScriptShortcutRegistry::new();

        for m in self.registry.macros() {
            let legacy = macro_legacy_name(&m);
            self.script_registry.register_macro(RegisteredMacroCommand {
                id: legacy,
                title: m.name.clone(),
                script_name: m.script_path.clone(),
                script_sha256: m.script_sha256.clone(),
            });
        }

        let mut saved_for_registry = Vec::new();
        let mut automation_hotkeys = Vec::new();
        for rec in self.saved.values() {
            let Some(alias) = alias_of_legacy_name(&rec.legacy_name) else {
                self.missing.push(MissingMacroHotkey {
                    legacy_name: rec.legacy_name.clone(),
                    keys: rec.keys.clone(),
                    problem: problem_text(AliasProblem::MalformedAlias),
                });
                continue;
            };
            let recorded =
                (!rec.macro_name.is_empty() || !rec.script_sha256.is_empty()).then(|| {
                    MacroIdentity {
                        script_path: String::new(),
                        script_sha256: rec.script_sha256.clone(),
                        ordinal: 0,
                        name: rec.macro_name.clone(),
                    }
                });
            let resolution = self.registry.resolve(&alias, recorded.as_ref());
            if let Some(identity) = resolution.identity {
                let accel = accel_of_portable(&rec.keys);
                self.active_shortcuts.insert(
                    rec.legacy_name.clone(),
                    (identity.clone(), rec.keys.clone()),
                );
                saved_for_registry.push(SavedScriptBinding {
                    id: rec.legacy_name.clone(),
                    window: HotkeyWindow::Global,
                    shortcut: accel.clone(),
                });
                automation_hotkeys.push(AutomationHotkey {
                    id: rec.legacy_name.clone(),
                    shortcut: accel,
                    window: "Global".to_owned(),
                    name: identity.name,
                    script_sha256: identity.script_sha256,
                });
            } else {
                let prob = resolution.problem.unwrap_or(AliasProblem::MissingScript);
                self.missing.push(MissingMacroHotkey {
                    legacy_name: rec.legacy_name.clone(),
                    keys: rec.keys.clone(),
                    problem: problem_text(prob),
                });
            }
        }

        self.script_registry.load_saved(&saved_for_registry);
        let mut keymap = Keymap::with_defaults();
        keymap.apply_automation_hotkeys(&automation_hotkeys);
        self.keymap = keymap;
    }
}

fn matches_search(row: &MacroSettingsRow, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    row.macro_name.to_lowercase().contains(needle)
        || row.legacy_name.to_lowercase().contains(needle)
        || row.script.to_lowercase().contains(needle)
        || row.accel.to_lowercase().contains(needle)
}
