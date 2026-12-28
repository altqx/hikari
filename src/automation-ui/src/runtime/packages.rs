use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::Context;
use hikari_automation::{
    BackupScript, LuaScriptHost, RecommendedScriptSpec, ReinstallPlan, RunLineLevel, RunOutcome,
    ScriptHostEvent, reinstall_plan,
};
use hikari_lua_protocol::{DialogRequest, MacroSnapshot};

use super::{AutomationRuntime, AutomationRuntimeEvent, DialogReply, Wake, tr, tr_args};
use crate::packages::{
    PackageFailure, PackageJob, PackageJobKind, PackageScript, ScriptPackages,
    dependency_control_scripts, install_error, is_file_of, task_script, task_status,
};
use crate::progress::MacroFinishKind;
use crate::progress_card::first_meaningful_line;
use crate::script_dialog::{DialogShownOptions, ScriptDialogController};

const TASK_SCRIPT_NAME: &str = "DependencyControl";

/// An install or uninstall at work, in a Lua helper of its own.
pub(super) struct ActiveTask {
    host: LuaScriptHost,
    run: i32,
    job: PackageJob,
    script: PackageScript,
    file: PathBuf,
}

impl ActiveTask {
    pub(super) fn host(&self) -> &LuaScriptHost {
        &self.host
    }
}

impl AutomationRuntime {
    pub fn packages(&self) -> &ScriptPackages {
        &self.packages
    }

    /// The loaded file of a recommended script.
    pub fn package_file(&self, script: &RecommendedScriptSpec) -> Option<&str> {
        let mut paths = self.scripts.iter().map(|status| status.path.as_str());
        paths.find(|path| is_file_of(script, path))
    }

    pub fn read_packages(&mut self, cx: &mut Context<Self>) {
        self.plan(cx);
        let config = self
            .package_folder()
            .join("config")
            .join("l0.DependencyControl.json");
        self.packages
            .set_found(dependency_control_scripts(&config), self.autoload_paths());
        cx.notify();
    }

    pub fn install_package(&mut self, namespace: &str, cx: &mut Context<Self>) {
        if self.packages.install(namespace) {
            self.start_next_package(cx);
            cx.notify();
        }
    }

    pub fn uninstall_package(&mut self, namespace: &str, cx: &mut Context<Self>) {
        if self.packages.uninstall(namespace) {
            self.start_next_package(cx);
            cx.notify();
        }
    }

    /// The scripts of a backed-up DependencyControl record that can be installed again.
    pub fn reinstall_plan(&self, backup: &Path) -> ReinstallPlan {
        let shipped = self.config.shipped_dir.join("automation").join("Autoload");
        let mut names = Vec::new();
        for file in std::fs::read_dir(shipped).into_iter().flatten().flatten() {
            let stem = file
                .path()
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned());
            names.extend(stem);
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let config = backup.join("config").join("l0.DependencyControl.json");
        reinstall_plan(&config, &names)
    }

    pub fn reinstall_packages(&mut self, scripts: Vec<BackupScript>, cx: &mut Context<Self>) {
        self.read_packages(cx);
        self.packages.reinstall(scripts);
        self.start_next_package(cx);
        cx.notify();
    }

    fn package_folder(&self) -> &Path {
        let user = self.config.user_dir.as_deref();
        user.unwrap_or(&self.config.shipped_dir)
    }

    pub(super) fn start_next_package(&mut self, cx: &mut Context<Self>) {
        while !self.running()
            && !self.manager.busy()
            && let Some(job) = self.packages.start_next()
        {
            let Some(script) = self.packages.script(&job.namespace) else {
                self.packages.ended(None);
                continue;
            };
            let title = match job.kind {
                PackageJobKind::Install => "automation-install-6948a562",
                PackageJobKind::Uninstall => "automation-uninstall-9ed0f73a",
            };
            let title = tr_args(cx, title, &[("arg1", script.name.clone())]);
            match self.write_task(job.kind, &script, &title) {
                Ok(file) => self.start_task(job, script, file, &title, cx),
                Err(_) => self.packages.ended(Some(PackageFailure {
                    reason: tr(cx, "automation-the-user-folder-can-t"),
                    run: 0,
                })),
            }
        }
    }

    fn write_task(
        &self,
        kind: PackageJobKind,
        script: &PackageScript,
        title: &str,
    ) -> std::io::Result<PathBuf> {
        let folder = self.package_folder().join("temp");
        std::fs::create_dir_all(&folder)?;
        let what = match kind {
            PackageJobKind::Install => "install",
            PackageJobKind::Uninstall => "uninstall",
        };
        let file = folder.join(format!("hikari-{what}-{}.lua", script.namespace));
        std::fs::write(&file, task_script(kind, script, title))?;
        Ok(file)
    }

    fn start_task(
        &mut self,
        job: PackageJob,
        script: PackageScript,
        file: PathBuf,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let run = self.progress.begin_run(title, TASK_SCRIPT_NAME, "");
        let host = LuaScriptHost::new(
            &self.config.helper_path,
            file.to_string_lossy(),
            self.config.include_dirs(),
            self.manager.trace_level(),
        );
        if let Some(cache) = self.config.compile_cache() {
            host.set_compile_cache(cache);
        }
        host.set_dialog_handler(Some(Arc::clone(&self.asks.dialog)));
        host.set_service_handler(Some(Arc::clone(&self.asks.service)));
        let wakes = self.asks.wakes.clone();
        host.set_listener(Arc::new(move |event| {
            let _ = wakes.unbounded_send(Wake::Task(run, event));
        }));
        host.load();
        self.last_message.clear();
        self.task = Some(ActiveTask {
            host,
            run,
            job,
            script,
            file,
        });
        self.start_card_clock(cx);
        self.refresh(cx);
    }

    pub(super) fn task_event(&mut self, run: i32, event: ScriptHostEvent, cx: &mut Context<Self>) {
        let Some(task) = self.task.as_ref().filter(|task| task.run == run) else {
            return;
        };
        match event {
            ScriptHostEvent::Loaded if self.progress.cancelling() => {
                self.end_task(RunOutcome::Cancelled, "", cx);
            }
            ScriptHostEvent::Loaded => {
                if !task.host.run(0, &MacroSnapshot::default(), false) {
                    let error = task.host.last_error();
                    self.end_task(RunOutcome::Failed, &error, cx);
                }
            }
            ScriptHostEvent::LoadFailed(error) => self.end_task(RunOutcome::Failed, &error, cx),
            ScriptHostEvent::Unavailable(error) => {
                self.end_task(RunOutcome::HelperLost, &error, cx);
            }
            ScriptHostEvent::Finished { outcome, message } => self.end_task(outcome, &message, cx),
            ScriptHostEvent::Logged { text, level } => self
                .progress
                .log_output(&text, RunLineLevel::from_raw(level)),
            ScriptHostEvent::Progress(percent) => self.progress.set_progress(percent),
            ScriptHostEvent::Task(text) => self.progress.set_task(&text),
            ScriptHostEvent::Title(title) => self.progress.set_title(&title),
            ScriptHostEvent::MacroStarted => self.progress.macro_started(),
            ScriptHostEvent::DialogWithdrawn => self.close_dialog(cx),
            ScriptHostEvent::ServicesWithdrawn => self.withdraw_services(cx),
            ScriptHostEvent::FileRefused(_)
            | ScriptHostEvent::ForceStopOffered
            | ScriptHostEvent::CheckFinished => {}
        }
        cx.emit(AutomationRuntimeEvent::Changed);
        cx.notify();
    }

    /// Shows a dialog of a task's script; its answers aren't remembered.
    pub(super) fn present_task_dialog(
        &mut self,
        request: DialogRequest,
        reply: DialogReply,
        cx: &mut Context<Self>,
    ) {
        let title = self.progress.title().to_owned();
        let mut controller = ScriptDialogController::new();
        controller.present(
            title.clone(),
            request,
            reply,
            title,
            DialogShownOptions::default(),
        );
        self.open_dialog(controller, |_, _| {}, cx);
    }

    fn end_task(&mut self, outcome: RunOutcome, message: &str, cx: &mut Context<Self>) {
        let Some(task) = self.task.take() else {
            return;
        };
        self.card_tick = None;
        self.close_dialog(cx);
        self.withdraw_services(cx);
        let _ = std::fs::remove_file(&task.file);
        let installing = task.job.kind == PackageJobKind::Install;
        let name = [("arg1", task.script.name.clone())];
        let (kind, text) = match outcome {
            RunOutcome::Ok if installing => (
                MacroFinishKind::Applied,
                tr_args(cx, "automation-is-installed", &name),
            ),
            RunOutcome::Ok => (
                MacroFinishKind::Applied,
                tr_args(cx, "automation-is-uninstalled", &name),
            ),
            RunOutcome::Cancelled if installing => (
                MacroFinishKind::Cancelled,
                tr(cx, "automation-the-install-was-cancelled"),
            ),
            RunOutcome::Cancelled => (
                MacroFinishKind::Cancelled,
                tr(cx, "automation-the-uninstall-was-cancelled"),
            ),
            RunOutcome::HelperLost | RunOutcome::ForceStopped => {
                self.progress.note(message, RunLineLevel::HostError);
                (
                    MacroFinishKind::Failed,
                    tr(cx, "automation-the-run-ended-before-it"),
                )
            }
            RunOutcome::Failed | RunOutcome::NotValid => {
                (MacroFinishKind::Failed, failure_text(message, cx))
            }
        };
        let failure = (kind == MacroFinishKind::Failed).then(|| PackageFailure {
            reason: first_meaningful_line(&text).to_owned(),
            run: task.run,
        });
        self.packages.ended(failure);
        self.progress.finish_run(kind, &text);
        self.last_message = text;
        self.read_packages(cx);
        if outcome == RunOutcome::Ok {
            self.progress.dismiss_card();
            if installing {
                self.load_installed(&task.script, cx);
            } else {
                self.unload_uninstalled(&task.script, cx);
            }
            self.read_packages(cx);
        }
        self.refresh(cx);
        self.continue_run_last(cx);
        self.start_next_package(cx);
        if self.pending_locale_reload && !self.running() {
            self.reload_for_locale(cx);
        }
    }

    fn load_installed(&mut self, script: &PackageScript, cx: &mut Context<Self>) {
        for path in self.autoload_paths() {
            if script.is_in(&path) {
                self.set_autoload_enabled(&path, true, cx);
                self.manager.load(&path);
            }
        }
        self.scripts = self.manager.scripts();
        if let Some(recommended) = script.recommended {
            cx.emit(AutomationRuntimeEvent::Installed(recommended));
        }
    }

    fn unload_uninstalled(&mut self, script: &PackageScript, cx: &mut Context<Self>) {
        let mut gone: Vec<String> = self.scripts.iter().map(|s| s.path.clone()).collect();
        gone.retain(|path| script.is_in(path) && !Path::new(path).exists());
        for path in gone {
            self.unload(&path, cx);
        }
    }

    pub(super) fn drop_task(&mut self) {
        if let Some(task) = self.task.take() {
            task.host.terminate();
            let _ = std::fs::remove_file(&task.file);
        }
    }
}

fn failure_text(message: &str, cx: &gpui::App) -> String {
    let message = message.trim();
    match task_status(message) {
        Some("unmanaged") => tr(cx, "automation-dependencycontrol-has-no-record-of"),
        Some("locked") => tr(cx, "automation-some-of-its-files-couldn"),
        Some(status) => match status.parse().ok().and_then(install_error) {
            Some(id) => tr(cx, id),
            None => {
                let id = "automation-dependencycontrol-couldn-t-install-it";
                tr_args(cx, id, &[("arg1", status.to_owned())])
            }
        },
        None if message.is_empty() => tr(cx, "automation-the-run-ended-before-it"),
        None => message.to_owned(),
    }
}
