use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::Path;

use hikari_automation::{
    AutomationFolders, BUILTIN_KARAOKE_TEMPLATER, DocumentScripts, MacroRef, RunLineLevel,
    dependency_validations, is_builtin_script, script_file_name, script_in_folder,
    script_info_path_for, script_info_script_paths, script_info_with_script,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_lua_protocol::ScriptStatus;
use hikari_settings::{MemoryStorage, Settings, SettingsStorage, ids};

use crate::panel::{AutomationPanelController, MacroCheckOutcome};
use crate::progress::{AutomationProgressController, MacroFinishKind};

pub const BUILTIN_TEMPLATER_MACROS: &[&str] = &[
    "Apply karaoke template",
    "Apply karaoke template (selected lines)",
];

pub const MAX_MACRO_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;

thread_local! {
    static DOC_SCRIPTS_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

fn tr(id: &str) -> String {
    DOC_SCRIPTS_I18N.with(|cell| cell.get_or_init(I18n::bundled).get(id).into_owned())
}

fn tr_1(id: &str, arg1: &str) -> String {
    DOC_SCRIPTS_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        i18n.format(id, &args)
    })
}

fn tr_3(id: &str, arg1: &str, arg2: &str, arg3: &str) -> String {
    DOC_SCRIPTS_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        args.set("arg3", arg3);
        i18n.format(id, &args)
    })
}

fn tr_count(id: &str, count: usize) -> String {
    DOC_SCRIPTS_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        i18n.format(id, &args)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustPromptSpec {
    pub scripts: Vec<String>,
    pub folders: Vec<String>,
    pub title: String,
    pub body: String,
    pub trust_checkbox_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastScriptOutcome {
    Started {
        script_path: String,
        ordinal: usize,
    },
    WaitingForActiveMacro,
    WaitingForTrustPrompt(TrustPromptSpec),
    NoScripts,
    NoMacros {
        script_name: String,
    },
    LoadFailedOfferEditor {
        script_path: String,
        message: String,
    },
    TooLarge {
        message: String,
    },
}

/// Normalizes a folder path (including Windows UNC `\\server\share\dir` paths) for trust comparison.
pub fn parent_folder_key(script_path: &str) -> String {
    if script_path.starts_with("\\\\") || script_path.starts_with("//") {
        let normalized = script_path.replace('/', "\\");
        if let Some(pos) = normalized.rfind('\\')
            && pos > 2
        {
            return normalized[..pos].to_owned();
        }
        return normalized;
    }
    Path::new(script_path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_absolute_script_path(path: &str) -> bool {
    if path.starts_with('/') || path.starts_with('\\') {
        return true;
    }
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

pub fn resolve_document_script_path(document_dir: &Path, raw_entry: &str) -> String {
    let trimmed = raw_entry.trim();
    if is_absolute_script_path(trimmed) {
        return trimmed.to_owned();
    }
    let base = document_dir.to_string_lossy();
    if base.is_empty() {
        return trimmed.to_owned();
    }
    let sep = if base.contains('\\') && !base.contains('/') {
        '\\'
    } else {
        '/'
    };
    if base.ends_with('/') || base.ends_with('\\') {
        format!("{base}{trimmed}")
    } else {
        format!("{base}{sep}{trimmed}")
    }
}

/// Coordinates document-listed Automation scripts, folder trust, autoload disabling, and size caps.
pub struct DocumentScriptsController<S: SettingsStorage = MemoryStorage> {
    settings: Settings<S>,
    folders: AutomationFolders,
    reported_builtin_collisions: BTreeSet<String>,
    pending_trust: Option<TrustPromptSpec>,
    queued_last_script_run: Option<String>,
    document_scripts: Vec<String>,
    last_loaded_script: Option<String>,
    document_bytes: usize,
    editor_offered_for: Option<String>,
}

impl Default for DocumentScriptsController<MemoryStorage> {
    fn default() -> Self {
        Self::new(
            Settings::new(MemoryStorage::default()),
            AutomationFolders::default(),
        )
    }
}

impl<S: SettingsStorage> DocumentScriptsController<S> {
    pub fn new(settings: Settings<S>, folders: AutomationFolders) -> Self {
        Self {
            settings,
            folders,
            reported_builtin_collisions: BTreeSet::new(),
            pending_trust: None,
            queued_last_script_run: None,
            document_scripts: Vec::new(),
            last_loaded_script: None,
            document_bytes: 0,
            editor_offered_for: None,
        }
    }

    pub fn settings(&self) -> &Settings<S> {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings<S> {
        &mut self.settings
    }

    pub fn set_document_bytes(&mut self, bytes: usize) {
        self.document_bytes = bytes;
    }

    pub fn document_scripts(&self) -> &[String] {
        &self.document_scripts
    }

    pub fn pending_trust(&self) -> Option<&TrustPromptSpec> {
        self.pending_trust.as_ref()
    }

    pub fn editor_offered_for(&self) -> Option<&str> {
        self.editor_offered_for.as_deref()
    }

    pub fn trusted_folders(&self) -> Vec<String> {
        self.settings.list(ids::TRUST_FOLDERS)
    }

    pub fn trust_folder(&mut self, folder: impl Into<String>) {
        let folder = folder.into();
        if folder.is_empty() {
            return;
        }
        let mut folders = self.trusted_folders();
        if !folders.iter().any(|f| f == &folder) {
            folders.push(folder);
            let _ = self.settings.set(ids::TRUST_FOLDERS, folders);
        }
    }

    pub fn untrust_folder(&mut self, folder: &str) {
        let mut folders = self.trusted_folders();
        folders.retain(|f| f != folder);
        let _ = self.settings.set(ids::TRUST_FOLDERS, folders);
    }

    /// Whether `script_path` may load without asking: the built-in script, or one inside an autoload
    /// folder, the user's include folder or a folder the user trusts.
    pub fn is_trusted(&self, script_path: &str) -> bool {
        let windows_path = cfg!(windows) || script_path.starts_with("\\\\");
        let trusted = self.trusted_folders();
        is_builtin_script(script_path)
            || self
                .folders
                .autoload
                .iter()
                .chain(self.folders.include.last())
                .chain(&trusted)
                .any(|folder| script_in_folder(script_path, folder, windows_path))
    }

    pub fn parse_header_scripts(&self, document_dir: &Path, header_value: &str) -> Vec<String> {
        let folder = document_dir.to_string_lossy();
        script_info_script_paths(header_value, &folder)
            .into_iter()
            .filter(|raw| !raw.trim().is_empty())
            .map(|raw| resolve_document_script_path(document_dir, &raw))
            .collect()
    }

    /// Appends `script_path` to the ASS `Automation Scripts:` header value and sets it as the last script.
    pub fn add_script_to_document(
        &mut self,
        document_dir: &Path,
        current_header: &str,
        script_path: &str,
    ) -> String {
        let dir_str = document_dir.to_string_lossy();
        let stored = script_info_path_for(script_path, &dir_str, "", cfg!(windows));
        let updated = script_info_with_script(current_header, &stored);
        let resolved = resolve_document_script_path(document_dir, script_path);
        if !self.document_scripts.iter().any(|s| s == &resolved) {
            self.document_scripts.push(resolved.clone());
        }
        self.last_loaded_script = Some(resolved);
        updated
    }

    /// Inspects document-declared scripts and either trusts/loads them or opens a trust prompt.
    pub fn evaluate_document_scripts(
        &mut self,
        document_dir: &Path,
        header_value: &str,
    ) -> Result<Vec<String>, TrustPromptSpec> {
        let resolved = self.parse_header_scripts(document_dir, header_value);
        self.document_scripts = resolved.clone();
        self.last_loaded_script = resolved.last().cloned();
        let untrusted: Vec<String> = resolved
            .iter()
            .filter(|s| !self.is_trusted(s))
            .cloned()
            .collect();
        if untrusted.is_empty() {
            self.pending_trust = None;
            return Ok(resolved);
        }
        let mut folder_set = BTreeSet::new();
        for s in &untrusted {
            folder_set.insert(parent_folder_key(s));
        }
        let folders: Vec<String> = folder_set.into_iter().collect();
        let trust_checkbox_label = if folders.len() == 1 {
            tr("automation-always-trust-scripts-in-this")
        } else {
            tr("automation-always-trust-scripts-in-these")
        };
        let prompt = TrustPromptSpec {
            scripts: untrusted.clone(),
            folders,
            title: tr_count("automation-this-subtitle-file-wants-to", untrusted.len()),
            body: tr("automation-scripts-can-read-change-and"),
            trust_checkbox_label,
        };
        self.pending_trust = Some(prompt.clone());
        Err(prompt)
    }

    pub fn answer_trust_prompt(&mut self, load: bool, always_trust: bool) -> Vec<String> {
        let Some(prompt) = self.pending_trust.take() else {
            return Vec::new();
        };
        if !load {
            self.queued_last_script_run = None;
            return Vec::new();
        }
        if always_trust {
            for folder in &prompt.folders {
                self.trust_folder(folder.clone());
            }
        }
        self.document_scripts.clone()
    }

    /// Unloads a script that collides with the built-in Karaoke Templater's macros and records a single report.
    pub fn reject_builtin_templater_collision(
        &mut self,
        status: &ScriptStatus,
        panel: &mut AutomationPanelController,
        progress: &mut AutomationProgressController,
    ) -> bool {
        if is_builtin_script(&status.path) {
            return false;
        }
        let colliding: Vec<&str> = status
            .info
            .macros
            .iter()
            .map(|m| m.name.as_str())
            .filter(|name| BUILTIN_TEMPLATER_MACROS.contains(name))
            .collect();
        if colliding.is_empty() {
            return false;
        }
        let _ = panel.unload(&status.path);
        if self.reported_builtin_collisions.insert(status.path.clone()) {
            let names = colliding.join(", ");
            let msg = tr_1("automation-not-loaded-its-macros-are", &names);
            let id = progress.begin_run(
                &tr("automation-karaoke"),
                script_file_name(&status.path),
                "",
            );
            progress.finish_run(MacroFinishKind::Failed, &msg);
            let _ = id;
        }
        true
    }

    pub fn disabled_autoload(&self) -> Vec<String> {
        self.settings.list(ids::AUTOMATION_DISABLED_AUTOLOAD)
    }

    pub fn set_autoload_enabled(
        &mut self,
        script_path: &str,
        enabled: bool,
        panel: &mut AutomationPanelController,
    ) -> bool {
        if let Some(row) = panel.script(script_path)
            && !row.enabled_checkbox_interactive()
        {
            return false;
        }
        let file = script_file_name(script_path).to_owned();
        let mut disabled = self.disabled_autoload();
        if enabled {
            disabled.retain(|f| f != &file);
        } else if !disabled.iter().any(|f| f == &file) {
            disabled.push(file);
        }
        let _ = self
            .settings
            .set(ids::AUTOMATION_DISABLED_AUTOLOAD, disabled);
        panel.toggle_autoload(script_path);
        true
    }

    pub fn check_document_size_for_macro(&self, macro_name: &str) -> Result<(), String> {
        if self.document_bytes <= MAX_MACRO_DOCUMENT_BYTES {
            return Ok(());
        }
        let needed_mb = self.document_bytes.div_ceil(1024 * 1024);
        let limit_mb = MAX_MACRO_DOCUMENT_BYTES / (1024 * 1024);
        Err(tr_3(
            "automation-can-t-run-on-this-44f0c9a8",
            macro_name,
            &needed_mb.to_string(),
            &limit_mb.to_string(),
        ))
    }

    pub fn check_document_size_for_menu(&self) -> Option<MacroCheckOutcome> {
        if self.document_bytes <= MAX_MACRO_DOCUMENT_BYTES {
            return None;
        }
        Some(MacroCheckOutcome::TooLarge {
            needed_mb: self.document_bytes.div_ceil(1024 * 1024) as u64,
            limit_mb: (MAX_MACRO_DOCUMENT_BYTES / (1024 * 1024)) as u64,
        })
    }

    pub fn run_last_document_script(
        &mut self,
        panel: &mut AutomationPanelController,
    ) -> LastScriptOutcome {
        let Some(path) = self.last_loaded_script.clone() else {
            return LastScriptOutcome::NoScripts;
        };
        if let Some(prompt) = &self.pending_trust {
            self.queued_last_script_run = Some(path);
            return LastScriptOutcome::WaitingForTrustPrompt(prompt.clone());
        }
        if panel.is_macro_running() {
            self.queued_last_script_run = Some(path);
            return LastScriptOutcome::WaitingForActiveMacro;
        }
        let Some(row) = panel.script(&path) else {
            return LastScriptOutcome::NoScripts;
        };
        if row.state == crate::panel::ScriptRowState::Failed {
            self.editor_offered_for = Some(path.clone());
            let msg = tr_1("automation-did-not-load-its-error", &row.name);
            return LastScriptOutcome::LoadFailedOfferEditor {
                script_path: path,
                message: msg,
            };
        }
        let Some(first_macro) = row.macros.first() else {
            return LastScriptOutcome::NoMacros {
                script_name: row.name.clone(),
            };
        };
        if let Err(message) = self.check_document_size_for_macro(&first_macro.name) {
            return LastScriptOutcome::TooLarge { message };
        }
        if panel.begin_macro_run(&path, 0) {
            LastScriptOutcome::Started {
                script_path: path,
                ordinal: 0,
            }
        } else {
            LastScriptOutcome::WaitingForActiveMacro
        }
    }

    pub fn on_active_macro_finished(
        &mut self,
        panel: &mut AutomationPanelController,
    ) -> Option<LastScriptOutcome> {
        let _ = self.queued_last_script_run.take()?;
        Some(self.run_last_document_script(panel))
    }

    /// Computes dependency validation steps before running a macro whose dependencies have validators.
    pub fn planned_dependency_validations(
        scripts: &[ScriptStatus],
        script_path: &str,
    ) -> Vec<MacroRef> {
        dependency_validations(scripts, script_path)
    }

    pub fn record_validation_failure(
        progress: &mut AutomationProgressController,
        script_name: &str,
        error: &str,
    ) {
        let headline = tr_1("automation-validation-lua-script-failed", script_name);
        progress.log_output(&format!("{headline}: {error}\n"), RunLineLevel::HostError);
        progress.finish_run(MacroFinishKind::Failed, &headline);
    }

    pub fn empty_document_scripts_message() -> String {
        tr("automation-this-subtitle-file-does-not")
    }

    pub fn builtin_templater_path() -> &'static str {
        BUILTIN_KARAOKE_TEMPLATER
    }

    pub fn document_scripts_helper() -> DocumentScripts {
        DocumentScripts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_lua_protocol::{ScriptInfo, ScriptMacro, ScriptState};

    #[test]
    fn untrusted_and_unc_scripts_require_trust_and_respect_path_separators_and_size_cap() {
        assert_eq!(
            resolve_document_script_path(Path::new("/work"), "a.lua"),
            "/work/a.lua"
        );
        assert_eq!(
            resolve_document_script_path(Path::new(r"C:\work"), "a.lua"),
            r"C:\work\a.lua"
        );
        assert_eq!(
            resolve_document_script_path(Path::new("/work"), r"\\srv\share\a.lua"),
            r"\\srv\share\a.lua"
        );

        let mut doc = DocumentScriptsController::default();
        let prompt = doc
            .evaluate_document_scripts(Path::new("/local"), r"|\\server\share\scripts\a.lua")
            .expect_err("untrusted UNC script must prompt");
        assert_eq!(prompt.folders, vec![r"\\server\share\scripts"]);
        assert!(doc.answer_trust_prompt(false, false).is_empty());

        let _ =
            doc.evaluate_document_scripts(Path::new("/local"), r"|\\server\share\scripts\a.lua");
        assert_eq!(
            doc.answer_trust_prompt(true, true),
            vec![r"\\server\share\scripts\a.lua"]
        );
        assert!(doc.is_trusted(r"\\server\share\scripts\b.lua"));

        doc.trust_folder("/work");
        let loaded = doc
            .evaluate_document_scripts(Path::new("/work"), "|a.lua")
            .expect("trusted folder loads");
        assert_eq!(loaded, vec!["/work/a.lua"]);
        doc.set_document_bytes(MAX_MACRO_DOCUMENT_BYTES + 1024 * 1024);

        let mut panel = AutomationPanelController::new();
        panel.upsert_status(&ScriptStatus {
            path: "/work/a.lua".into(),
            state: ScriptState::Ready,
            info: ScriptInfo {
                name: "A".into(),
                macros: vec![ScriptMacro {
                    name: "Run".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        });
        assert!(matches!(
            doc.run_last_document_script(&mut panel),
            LastScriptOutcome::TooLarge { .. }
        ));
    }

    #[test]
    fn a_trusted_folder_covers_only_the_scripts_inside_it() {
        let mut doc = DocumentScriptsController::default();
        doc.trust_folder("/work/scripts");
        doc.trust_folder(r"\\server\share\scripts");
        for inside in [
            "/work/scripts/a.lua",
            "/work/scripts/more/a.lua",
            r"\\server\share\scripts\a.lua",
        ] {
            let loaded = doc.evaluate_document_scripts(Path::new("/elsewhere"), inside);
            assert_eq!(loaded, Ok(vec![inside.to_owned()]));
        }
        let mut outside = vec![
            "/work/a.lua",
            "/work/scripts-2/a.lua",
            "/work/scripts/../a.lua",
            r"\\server\share\a.lua",
            r"\\server\share\scripts\..\a.lua",
            "a.lua",
        ];
        if cfg!(not(windows)) {
            outside.push("/work/Scripts/a.lua");
        }
        for script in outside {
            let asked = doc.evaluate_document_scripts(Path::new("/elsewhere"), script);
            assert!(asked.is_err(), "{script} loaded without asking");
            assert!(doc.answer_trust_prompt(false, false).is_empty());
        }
    }
}
