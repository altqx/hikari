use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use hikari_automation::{
    AutomationReset, AutomationResetOutcome, RecommendedScriptSpec, ReinstallPlan, native_scripts,
    recommended_script_specs, script_file_name,
};
use hikari_i18n::{FluentArgs, I18n};

const MAX_DEPCTRL_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

thread_local! {
    static PACKAGES_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

fn tr(id: &str) -> String {
    PACKAGES_I18N.with(|cell| cell.get_or_init(I18n::bundled).get(id).into_owned())
}

fn tr_1(id: &str, arg1: &str) -> String {
    PACKAGES_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        i18n.format(id, &args)
    })
}

fn tr_count(id: &str, count: usize) -> String {
    PACKAGES_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        i18n.format(id, &args)
    })
}

/// The message id for why DependencyControl refused an install; `None` for a status without words.
pub(crate) fn install_error(status: i32) -> Option<&'static str> {
    Some(match status {
        -1 => "automation-dependencycontrol-s-updater-is-turned",
        -5 => "automation-dependencycontrol-is-busy-with-another",
        -6 | -17 => "automation-its-feed-has-no-release",
        -7 => "automation-couldn-t-read-the-feed",
        -15 => "automation-a-module-it-needs-couldn",
        -16 => "automation-dependencycontrol-doesn-t-trust-its",
        -18 => "automation-the-install-was-cancelled",
        -19 => "automation-dependencycontrol-blocks-its-feed",
        -35 => "automation-a-downloaded-file-didn-t",
        -50 => "automation-a-file-couldn-t-be-40b159f8",
        -140 | -245 => "automation-a-file-couldn-t-be-6246cae1",
        _ => return None,
    })
}

/// Lists DependencyControl-managed macro namespaces from `l0.DependencyControl.json`.
pub fn dependency_control_scripts(config_file: &Path) -> Vec<String> {
    let Ok(meta) = fs::symlink_metadata(config_file) else {
        return Vec::new();
    };
    let ft = meta.file_type();
    if !ft.is_file() || ft.is_symlink() {
        return Vec::new();
    }
    let Ok(file) = fs::File::open(config_file) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_DEPCTRL_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || (bytes.len() as u64) > MAX_DEPCTRL_CONFIG_BYTES
    {
        return Vec::new();
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    let Some(macros) = json.get("macros").and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    macros.keys().cloned().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageJobKind {
    Install,
    Uninstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageJob {
    pub namespace: String,
    pub kind: PackageJobKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageState {
    Install,
    Queued,
    Installing,
    Uninstalling,
    Installed,
    Manual,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFailure {
    pub reason: String,
    /// The run whose log tells more; 0 for none.
    pub run: i32,
}

pub(crate) fn is_file_of(script: &RecommendedScriptSpec, path: &str) -> bool {
    let name = script_file_name(path);
    if cfg!(windows) {
        name.eq_ignore_ascii_case(script.file_name)
    } else {
        name == script.file_name
    }
}

/// The recommended scripts: which are installed, and the installs and uninstalls still to run.
#[derive(Debug, Default)]
pub struct ScriptPackages {
    records: BTreeSet<String>,
    files: Vec<String>,
    current: Option<PackageJob>,
    queue: VecDeque<PackageJob>,
    failures: BTreeMap<String, PackageFailure>,
}

impl ScriptPackages {
    pub fn script(namespace: &str) -> Option<&'static RecommendedScriptSpec> {
        recommended_script_specs()
            .iter()
            .find(|script| script.namespace == namespace)
    }

    /// Takes DependencyControl's records and the scripts in the autoload folders.
    pub fn set_found(&mut self, records: Vec<String>, files: Vec<String>) {
        self.records = records.into_iter().collect();
        self.files = files;
    }

    pub fn state(&self, script: &RecommendedScriptSpec) -> PackageState {
        let namespace = script.namespace;
        if let Some(job) = &self.current
            && job.namespace == namespace
        {
            return match job.kind {
                PackageJobKind::Install => PackageState::Installing,
                PackageJobKind::Uninstall => PackageState::Uninstalling,
            };
        }
        if self.queue.iter().any(|job| job.namespace == namespace) {
            PackageState::Queued
        } else if self.records.contains(namespace) {
            PackageState::Installed
        } else if self.files.iter().any(|file| is_file_of(script, file)) {
            PackageState::Manual
        } else if self.failures.contains_key(namespace) {
            PackageState::Failed
        } else {
            PackageState::Install
        }
    }

    pub fn failure(&self, namespace: &str) -> Option<&PackageFailure> {
        self.failures.get(namespace)
    }

    /// Queues an install, unless the script is there or on its way.
    pub fn install(&mut self, namespace: &str) -> bool {
        self.add(namespace, PackageJobKind::Install, |state| {
            matches!(state, PackageState::Install | PackageState::Failed)
        })
    }

    /// Queues the uninstall of a script that DependencyControl installed.
    pub fn uninstall(&mut self, namespace: &str) -> bool {
        self.add(namespace, PackageJobKind::Uninstall, |state| {
            state == PackageState::Installed
        })
    }

    fn add(
        &mut self,
        namespace: &str,
        kind: PackageJobKind,
        fits: impl Fn(PackageState) -> bool,
    ) -> bool {
        if !Self::script(namespace).is_some_and(|script| fits(self.state(script))) {
            return false;
        }
        self.failures.remove(namespace);
        self.queue.push_back(PackageJob {
            namespace: namespace.to_owned(),
            kind,
        });
        true
    }

    /// Takes the next job off the queue; it is at work until [`Self::ended`].
    pub fn start_next(&mut self) -> Option<PackageJob> {
        if self.current.is_none() {
            self.current = self.queue.pop_front();
            return self.current.clone();
        }
        None
    }

    pub fn ended(&mut self, failure: Option<PackageFailure>) {
        if let (Some(job), Some(failure)) = (self.current.take(), failure) {
            self.failures.insert(job.namespace, failure);
        }
    }
}

fn lua_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' | '"' => out.extend(['\\', c]),
            c if c < ' ' => out.push_str(&format!("\\{:03}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The Lua script that has DependencyControl do `kind`; its only macro is named `title`.
pub(crate) fn task_script(
    kind: PackageJobKind,
    script: &RecommendedScriptSpec,
    title: &str,
) -> String {
    let title = lua_string(title);
    let namespace = lua_string(script.namespace);
    let body = match kind {
        PackageJobKind::Install => {
            let (name, feed) = (lua_string(script.name), lua_string(script.feed));
            format!(
                r#"    local record = {{namespace = {namespace}, name = {name}, feed = {feed}, virtual = true}}
    local task, status, detail = DepCtrl.updater:addTask(record, nil, nil, nil, nil,
        DepCtrl.UpdateTask.UpdateReason.UserRequested)
    if task then
        status, detail = task:run()
        DepCtrl.updater:releaseLock()
    else
        aegisub.log("%s\n", DepCtrl.UpdateTask.getUpdaterErrorMsg(status, record.name,
            DepCtrl.Domain.ScriptType.Automation, true, detail))
    end
    if type(status) ~= "number" or status < 0 then
        error("depctrl " .. tostring(status), 0)
    end
"#
            )
        }
        PackageJobKind::Uninstall => format!(
            r#"    local config = DepCtrl.config:getSectionHandler()
    local record = config.c.macros and config.c.macros[{namespace}]
    if not record then
        error("depctrl unmanaged", 0)
    end
    local done, details = DepCtrl(record):uninstall()
    if done == nil then
        aegisub.log("%s\n", tostring(details))
        error("depctrl unmanaged", 0)
    elseif not done then
        error("depctrl locked", 0)
    end
"#
        ),
    };
    format!(
        "script_name = {title}\nlocal DepCtrl = require(\"l0.DependencyControl\")\n\
         aegisub.register_macro(script_name, \"\", function()\n{body}end)\n"
    )
}

/// What a task's error says after `depctrl `: a status number, `unmanaged` or `locked`.
pub(crate) fn task_status(message: &str) -> Option<&str> {
    let rest = &message[message.find("depctrl ")? + "depctrl ".len()..];
    let end = rest.find(|c: char| c != '-' && !c.is_ascii_alphanumeric());
    let status = &rest[..end.unwrap_or(rest.len())];
    (status == "unmanaged" || status == "locked" || status.parse::<i32>().is_ok()).then_some(status)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetReinstallRow {
    pub namespace: String,
    pub name: String,
    pub feed: String,
    pub state: PackageState,
}

/// Controller for the one-time Automation folder reset notice popup.
pub struct AutomationResetPopupController {
    visible: bool,
    title: String,
    body: String,
    backup_folder: PathBuf,
    moved_files: Vec<String>,
    native_replacements: Vec<String>,
    reinstall_rows: Vec<ResetReinstallRow>,
    failed: bool,
}

impl AutomationResetPopupController {
    pub fn from_reset(reset: &AutomationReset, plan: Option<&ReinstallPlan>) -> Self {
        match reset.outcome {
            AutomationResetOutcome::None | AutomationResetOutcome::Cleared => Self {
                visible: false,
                title: String::new(),
                body: String::new(),
                backup_folder: PathBuf::new(),
                moved_files: Vec::new(),
                native_replacements: Vec::new(),
                reinstall_rows: Vec::new(),
                failed: false,
            },
            AutomationResetOutcome::Moved => {
                let mut native_replacements = Vec::new();
                for n in native_scripts() {
                    let label = tr("automation-now-built-in");
                    native_replacements.push(format!("{}: {}", n.namespace, label));
                }
                let moved_files: Vec<String> = if !reset.moved.is_empty() {
                    reset.moved.clone()
                } else {
                    plan.map(|p| p.queued.iter().map(|s| s.name.clone()).collect())
                        .unwrap_or_default()
                };
                let reinstall_rows: Vec<ResetReinstallRow> = plan
                    .map(|p| {
                        p.queued
                            .iter()
                            .map(|s| ResetReinstallRow {
                                namespace: s.namespace.clone(),
                                name: s.name.clone(),
                                feed: s.feed.clone(),
                                state: PackageState::Install,
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                Self {
                    visible: true,
                    title: tr("automation-automation-folder-reset"),
                    body: tr("automation-the-karaoke-templater-and-several"),
                    backup_folder: reset.backup.clone(),
                    moved_files,
                    native_replacements,
                    reinstall_rows,
                    failed: false,
                }
            }
            AutomationResetOutcome::Failed => Self {
                visible: true,
                title: tr("automation-automation-folder-not-reset"),
                body: tr_1("automation-your-automation-folder-wasn-t", &reset.reason),
                backup_folder: PathBuf::new(),
                moved_files: Vec::new(),
                native_replacements: Vec::new(),
                reinstall_rows: Vec::new(),
                failed: true,
            },
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn is_failed(&self) -> bool {
        self.failed
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn backup_folder(&self) -> &Path {
        &self.backup_folder
    }

    pub fn moved_files(&self) -> &[String] {
        &self.moved_files
    }

    pub fn native_replacements(&self) -> &[String] {
        &self.native_replacements
    }

    pub fn reinstall_rows(&self) -> &[ResetReinstallRow] {
        &self.reinstall_rows
    }

    pub fn show_reinstall_button(&self) -> bool {
        !self.failed && !self.reinstall_rows.is_empty()
    }

    pub fn reinstall_button_label(&self) -> String {
        tr_count("automation-reinstall-script-s", self.reinstall_rows.len())
    }

    pub fn queue_reinstall(&mut self, packages: &mut ScriptPackages) -> usize {
        let started = self
            .reinstall_rows
            .iter()
            .filter(|row| packages.install(&row.namespace))
            .count();
        self.sync_from_packages(packages);
        started
    }

    pub fn sync_from_packages(&mut self, packages: &ScriptPackages) {
        for row in &mut self.reinstall_rows {
            if let Some(script) = ScriptPackages::script(&row.namespace) {
                row.state = packages.state(script);
            }
        }
    }

    pub fn dismiss(&mut self) {
        self.visible = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_runs_at_a_time_and_a_failure_can_be_tried_again() {
        let script = |namespace| ScriptPackages::script(namespace).unwrap();
        let (signs, lines) = (script("arch.GitSigns"), script("arch.FocusLines"));
        let mut packages = ScriptPackages::default();
        packages.set_found(vec![], vec!["/user/arch.RWTools.lua".to_owned()]);
        assert_eq!(packages.state(script("arch.RWTools")), PackageState::Manual);
        assert!(!packages.install("arch.RWTools"));
        assert!(!packages.uninstall("arch.RWTools"));

        assert!(packages.install(signs.namespace));
        assert!(!packages.install(signs.namespace));
        assert!(packages.install(lines.namespace));
        assert_eq!(packages.start_next().unwrap().namespace, signs.namespace);
        assert_eq!(packages.start_next(), None);
        assert_eq!(packages.state(signs), PackageState::Installing);
        assert_eq!(packages.state(lines), PackageState::Queued);

        packages.ended(Some(PackageFailure {
            reason: "no network".to_owned(),
            run: 1,
        }));
        assert_eq!(packages.state(signs), PackageState::Failed);
        assert_eq!(packages.start_next().unwrap().namespace, lines.namespace);
        packages.ended(None);
        packages.set_found(vec![lines.namespace.to_owned()], vec![]);
        assert_eq!(packages.state(lines), PackageState::Installed);
        assert!(packages.uninstall(lines.namespace));
        assert!(packages.install(signs.namespace));
        assert_eq!(packages.failure(signs.namespace), None);
    }

    #[test]
    fn names_stay_inside_their_lua_strings_and_a_tasks_error_gives_its_status() {
        assert_eq!(lua_string("a\"\\\n1"), r#""a\"\\\0101""#);
        for (message, status) in [
            ("depctrl -35", Some("-35")),
            ("task.lua:9: depctrl unmanaged\n", Some("unmanaged")),
            ("depctrl locked", Some("locked")),
            ("depctrl nil", None),
            ("module 'l0.DependencyControl' not found", None),
        ] {
            assert_eq!(task_status(message), status, "{message}");
        }
    }
}
