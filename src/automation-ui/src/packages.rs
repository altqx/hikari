use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use hikari_automation::{AutomationReset, AutomationResetOutcome, ReinstallPlan, native_scripts};
use hikari_i18n::{FluentArgs, I18n};

use crate::progress::{AutomationProgressController, MacroFinishKind};

const ARCH_FEED: &str = "https://raw.githubusercontent.com/TypesettingTools/arch1t3cht-Aegisub-Scripts/main/DependencyControl.json";
const ARCH_PROJECT: &str = "https://github.com/TypesettingTools/arch1t3cht-Aegisub-Scripts";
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendedScript {
    pub namespace: String,
    pub file_name: String,
    pub name: String,
    pub group: String,
    pub line: String,
    pub about: String,
    pub author: String,
    pub licence: String,
    pub requirement: String,
    pub project: String,
    pub feed: String,
}

pub fn recommended_script_groups() -> Vec<String> {
    vec![
        tr("automation-typesetting"),
        tr("automation-editing"),
        tr("automation-qc"),
        tr("automation-karaoke"),
    ]
}

pub fn recommended_scripts() -> Vec<RecommendedScript> {
    vec![
        RecommendedScript {
            namespace: "arch.DerivePerspTrack".into(),
            file_name: "arch.DerivePerspTrack.moon".into(),
            name: "Derive Perspective Track".into(),
            group: tr("automation-typesetting"),
            line: tr("automation-makes-a-power-pin-track"),
            about: "Create a power-pin track file from the outer perspective quads of a set of lines.".into(),
            author: "arch1t3cht".into(),
            licence: "MIT".into(),
            requirement: String::new(),
            project: ARCH_PROJECT.into(),
            feed: ARCH_FEED.into(),
        },
        RecommendedScript {
            namespace: "arch.FocusLines".into(),
            file_name: "arch.FocusLines.moon".into(),
            name: "Focus Lines".into(),
            group: tr("automation-typesetting"),
            line: tr("automation-draws-moving-focus-lines-frame"),
            about: "Draws moving focus lines.".into(),
            author: "arch1t3cht".into(),
            licence: "MIT".into(),
            requirement: String::new(),
            project: ARCH_PROJECT.into(),
            feed: ARCH_FEED.into(),
        },
        RecommendedScript {
            namespace: "arch.SplitSections".into(),
            file_name: "arch.SplitSections.moon".into(),
            name: "Split Tag Sections".into(),
            group: tr("automation-typesetting"),
            line: tr("automation-splits-a-line-at-its"),
            about: "Split subtitle lines at tags, creating a separate event for each section".into(),
            author: "arch1t3cht".into(),
            licence: "MIT".into(),
            requirement: String::new(),
            project: ARCH_PROJECT.into(),
            feed: ARCH_FEED.into(),
        },
        RecommendedScript {
            namespace: "arch.RWTools".into(),
            file_name: "arch.RWTools.lua".into(),
            name: "Rewriting Tools".into(),
            group: tr("automation-editing"),
            line: tr("automation-keeps-earlier-rewrites-of-a"),
            about: "Shortcuts for managing multiple rewrites of a line in one .ass event line.".into(),
            author: "arch1t3cht".into(),
            licence: "MIT".into(),
            requirement: String::new(),
            project: ARCH_PROJECT.into(),
            feed: ARCH_FEED.into(),
        },
        RecommendedScript {
            namespace: "arch.GitSigns".into(),
            file_name: "arch.GitSigns.moon".into(),
            name: "Git Signs".into(),
            group: tr("automation-qc"),
            line: tr("automation-marks-the-lines-changed-since"),
            about: "Displays git diffs in Aegisub".into(),
            author: "arch1t3cht".into(),
            licence: "MIT".into(),
            requirement: tr("automation-needs-git"),
            project: ARCH_PROJECT.into(),
            feed: ARCH_FEED.into(),
        },
        RecommendedScript {
            namespace: "arch.FixKFXBoilerplate".into(),
            file_name: "arch.FixKFXBoilerplate.moon".into(),
            name: "Fix KFX Boilerplate".into(),
            group: tr("automation-karaoke"),
            line: tr("automation-fixes-old-kfx-templates-so"),
            about: "Fix certain errors in boilerplate lines in old KFX templates on new Aegisub versions".into(),
            author: "arch1t3cht".into(),
            licence: "MIT".into(),
            requirement: String::new(),
            project: ARCH_PROJECT.into(),
            feed: ARCH_FEED.into(),
        },
    ]
}

/// Maps a DependencyControl status code to its localized user-facing reason.
pub fn install_error_reason(code: i32) -> String {
    match code {
        -1 => tr("automation-dependencycontrol-s-updater-is-turned"),
        -5 => tr("automation-dependencycontrol-is-busy-with-another"),
        -6 | -17 => tr("automation-its-feed-has-no-release"),
        -7 => tr("automation-couldn-t-read-the-feed"),
        -15 => tr("automation-a-module-it-needs-couldn"),
        -16 => tr("automation-dependencycontrol-doesn-t-trust-its"),
        -18 => tr("automation-the-install-was-cancelled"),
        -19 => tr("automation-dependencycontrol-blocks-its-feed"),
        -35 => tr("automation-a-downloaded-file-didn-t"),
        -50 => tr("automation-a-file-couldn-t-be-40b159f8"),
        -140 | -245 => tr("automation-a-file-couldn-t-be-6246cae1"),
        other => tr_1(
            "automation-dependencycontrol-couldn-t-install-it",
            &other.to_string(),
        ),
    }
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

impl PackageState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Queued => "queued",
            Self::Installing => "installing",
            Self::Uninstalling => "uninstalling",
            Self::Installed => "installed",
            Self::Manual => "manual",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFailure {
    pub error: String,
    pub run_id: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageEntry {
    pub script: RecommendedScript,
    pub state: PackageState,
    pub path: Option<PathBuf>,
    pub error: String,
    pub run_id: Option<i32>,
    pub can_uninstall: bool,
    pub manual_note: String,
}

fn matches_script_file(script: &RecommendedScript, file_name: &str) -> bool {
    if cfg!(windows) {
        if script.file_name.is_empty() {
            Path::new(file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(&script.namespace))
        } else {
            file_name.eq_ignore_ascii_case(&script.file_name)
        }
    } else if script.file_name.is_empty() {
        Path::new(file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem == script.namespace)
    } else {
        file_name == script.file_name
    }
}

/// Manages DependencyControl-backed recommended script installation, queueing, and uninstallation.
pub struct ScriptPackagesController {
    scripts: Vec<RecommendedScript>,
    user_dir: PathBuf,
    records: BTreeSet<String>,
    autoload_files: BTreeMap<String, PathBuf>,
    current: Option<PackageJob>,
    queue: VecDeque<PackageJob>,
    failures: BTreeMap<String, PackageFailure>,
    installed_events: Vec<(String, String)>,
}

impl ScriptPackagesController {
    pub fn new(user_dir: impl Into<PathBuf>, scripts: Vec<RecommendedScript>) -> Self {
        let mut this = Self {
            scripts,
            user_dir: user_dir.into(),
            records: BTreeSet::new(),
            autoload_files: BTreeMap::new(),
            current: None,
            queue: VecDeque::new(),
            failures: BTreeMap::new(),
            installed_events: Vec::new(),
        };
        this.refresh();
        this
    }

    pub fn autoload_dir(&self) -> PathBuf {
        self.user_dir.join("automation").join("autoload")
    }

    pub fn depctrl_config_path(&self) -> PathBuf {
        self.user_dir
            .join("config")
            .join("l0.DependencyControl.json")
    }

    pub fn refresh(&mut self) {
        self.records = dependency_control_scripts(&self.depctrl_config_path())
            .into_iter()
            .collect();
        self.autoload_files.clear();
        if let Ok(entries) = fs::read_dir(self.autoload_dir()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if entry
                    .file_type()
                    .is_ok_and(|ft| ft.is_file() && !ft.is_symlink())
                    && let Some(name) = path.file_name().and_then(|n| n.to_str())
                {
                    self.autoload_files.insert(name.to_owned(), path);
                }
            }
        }
    }

    pub fn current_job(&self) -> Option<&PackageJob> {
        self.current.as_ref()
    }

    pub fn queued_jobs(&self) -> &VecDeque<PackageJob> {
        &self.queue
    }

    pub fn installed_events(&self) -> &[(String, String)] {
        &self.installed_events
    }

    pub fn state_of(&self, namespace: &str) -> PackageState {
        if let Some(cur) = &self.current
            && cur.namespace == namespace
        {
            return match cur.kind {
                PackageJobKind::Install => PackageState::Installing,
                PackageJobKind::Uninstall => PackageState::Uninstalling,
            };
        }
        if self.queue.iter().any(|j| j.namespace == namespace) {
            return PackageState::Queued;
        }
        if self.records.contains(namespace) {
            return PackageState::Installed;
        }
        if let Some(script) = self.scripts.iter().find(|s| s.namespace == namespace)
            && self
                .autoload_files
                .keys()
                .any(|f| matches_script_file(script, f))
        {
            return PackageState::Manual;
        }
        if self.failures.contains_key(namespace) {
            PackageState::Failed
        } else {
            PackageState::Install
        }
    }

    pub fn entry(&self, namespace: &str) -> Option<PackageEntry> {
        let script = self
            .scripts
            .iter()
            .find(|s| s.namespace == namespace)?
            .clone();
        let state = self.state_of(namespace);
        let path = self
            .autoload_files
            .iter()
            .find(|(file, _)| matches_script_file(&script, file))
            .map(|(_, p)| p.clone());
        let failure = self.failures.get(namespace);
        let manual_note = if state == PackageState::Manual {
            tr("automation-not-installed-by-dependencycontrol-remov")
        } else {
            String::new()
        };
        Some(PackageEntry {
            script,
            state,
            path,
            error: failure.map(|f| f.error.clone()).unwrap_or_default(),
            run_id: failure.map(|f| f.run_id),
            can_uninstall: state == PackageState::Installed,
            manual_note,
        })
    }

    pub fn entries(&self) -> Vec<PackageEntry> {
        self.scripts
            .iter()
            .filter_map(|s| self.entry(&s.namespace))
            .collect()
    }

    pub fn install(
        &mut self,
        namespace: &str,
        progress: &mut AutomationProgressController,
    ) -> bool {
        let Some(script) = self.scripts.iter().find(|s| s.namespace == namespace) else {
            return false;
        };
        if matches!(
            self.state_of(namespace),
            PackageState::Installed
                | PackageState::Manual
                | PackageState::Installing
                | PackageState::Queued
        ) {
            return false;
        }
        self.failures.remove(namespace);
        let job = PackageJob {
            namespace: script.namespace.clone(),
            kind: PackageJobKind::Install,
        };
        if self.current.is_some() || progress.running() {
            self.queue.push_back(job);
            return true;
        }
        self.start_job(job, progress);
        true
    }

    pub fn uninstall(
        &mut self,
        namespace: &str,
        progress: &mut AutomationProgressController,
    ) -> bool {
        if self.state_of(namespace) != PackageState::Installed {
            return false;
        }
        let job = PackageJob {
            namespace: namespace.to_owned(),
            kind: PackageJobKind::Uninstall,
        };
        if self.current.is_some() || progress.running() {
            self.queue.push_back(job);
            return true;
        }
        self.start_job(job, progress);
        true
    }

    fn start_job(&mut self, job: PackageJob, progress: &mut AutomationProgressController) {
        let name = self
            .scripts
            .iter()
            .find(|s| s.namespace == job.namespace)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| job.namespace.clone());
        let title = match job.kind {
            PackageJobKind::Install => tr_1("automation-install-6948a562", &name),
            PackageJobKind::Uninstall => tr_1("automation-uninstall-9ed0f73a", &name),
        };
        progress.begin_run(&title, &job.namespace, "");
        self.current = Some(job);
    }

    /// Finishes the active install/uninstall job with `Ok(())` or `Err(depctrl_status_code)` and starts the next queued job.
    pub fn complete_current_job(
        &mut self,
        outcome: Result<Option<PathBuf>, i32>,
        progress: &mut AutomationProgressController,
    ) {
        let Some(job) = self.current.take() else {
            return;
        };
        let run_id = progress.run_id();
        let name = self
            .scripts
            .iter()
            .find(|s| s.namespace == job.namespace)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| job.namespace.clone());
        let file_name = self
            .scripts
            .iter()
            .find(|s| s.namespace == job.namespace)
            .map(|s| s.file_name.clone())
            .unwrap_or_else(|| format!("{}.lua", job.namespace));

        match (job.kind, outcome) {
            (PackageJobKind::Install, Ok(written_path)) => {
                let target = written_path.unwrap_or_else(|| self.autoload_dir().join(&file_name));
                self.records.insert(job.namespace.clone());
                self.autoload_files.insert(file_name, target);
                self.failures.remove(&job.namespace);
                self.installed_events
                    .push((job.namespace.clone(), name.clone()));
                let msg = tr_1("automation-is-installed", &name);
                progress.finish_run(MacroFinishKind::Applied, &msg);
            }
            (PackageJobKind::Uninstall, Ok(_)) => {
                self.records.remove(&job.namespace);
                if let Some(script) = self.scripts.iter().find(|s| s.namespace == job.namespace) {
                    let matching: Vec<String> = self
                        .autoload_files
                        .keys()
                        .filter(|f| matches_script_file(script, f))
                        .cloned()
                        .collect();
                    let autoload_dir = self.autoload_dir();
                    for k in matching {
                        if let Some(path) = self.autoload_files.remove(&k)
                            && path.starts_with(&autoload_dir)
                            && !path.components().any(|c| matches!(c, Component::ParentDir))
                            && fs::symlink_metadata(&path).is_ok_and(|m| {
                                let ft = m.file_type();
                                ft.is_file() && !ft.is_symlink()
                            })
                        {
                            let _ = fs::remove_file(path);
                        }
                    }
                }
                let msg = tr_1("automation-is-uninstalled", &name);
                progress.finish_run(MacroFinishKind::Applied, &msg);
            }
            (_, Err(code)) => {
                let reason = install_error_reason(code);
                self.failures.insert(
                    job.namespace.clone(),
                    PackageFailure {
                        error: reason.clone(),
                        run_id,
                    },
                );
                progress.finish_run(MacroFinishKind::Failed, &reason);
            }
        }

        if let Some(next) = self.queue.pop_front() {
            self.start_job(next, progress);
        }
    }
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

    pub fn queue_reinstall(
        &mut self,
        packages: &mut ScriptPackagesController,
        progress: &mut AutomationProgressController,
    ) -> usize {
        let mut started = 0;
        for row in &mut self.reinstall_rows {
            if packages.install(&row.namespace, progress) {
                row.state = packages.state_of(&row.namespace);
                started += 1;
            }
        }
        started
    }

    pub fn sync_from_packages(&mut self, packages: &ScriptPackagesController) {
        for row in &mut self.reinstall_rows {
            row.state = packages.state_of(&row.namespace);
        }
    }

    pub fn dismiss(&mut self) {
        self.visible = false;
    }
}
