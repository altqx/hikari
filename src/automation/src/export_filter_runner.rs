use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_lua_protocol::{DialogControl, DialogRequest, MacroSnapshot, ScriptState};
use hikari_tools::export_steps::{
    ExportFilterError, ExportFilterOutput, ExportFilterRunner, ExportScriptInfo,
    ExportStepSettings, ExportStepValue, ScriptFilterInfo, ScriptReadyState,
};

const KARAOKE_TEMPLATE_FILTER: &str = "Karaoke template";

use crate::filter_values::filter_settings;
use crate::macro_transaction::{apply_macro_result, snapshot_for_macro};
use crate::manager::AutomationManager;
use crate::registry::script_file_name;
use crate::script_host::{LuaScriptHost, RunOutcome, ScriptHostState};

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);
const BUSY_PATIENCE: Duration = Duration::from_secs(2);

/// Converts an export step's saved settings into the Lua filter dialog-request payload.
pub fn settings_dialog(settings: &ExportStepSettings) -> DialogRequest {
    let mut controls = Vec::with_capacity(settings.len());
    for (name, value) in settings {
        let mut control = DialogControl {
            name: name.clone(),
            ..DialogControl::default()
        };
        match value {
            ExportStepValue::Text(s) => {
                control.kind = "edit".to_owned();
                control.text = s.clone();
            }
            ExportStepValue::Int(i) => {
                control.kind = "intedit".to_owned();
                control.int_value =
                    i32::try_from(*i).unwrap_or(if *i < 0 { i32::MIN } else { i32::MAX });
            }
            ExportStepValue::Float(f) => {
                control.kind = "floatedit".to_owned();
                control.number = *f;
            }
            ExportStepValue::Bool(b) => {
                control.kind = "checkbox".to_owned();
                control.checked = *b;
            }
        }
        controls.push(control);
    }
    DialogRequest {
        controls,
        buttons: Vec::new(),
        button_ids: Vec::new(),
    }
}

/// Projects loaded automation scripts into the minimal metadata needed by `hikari-tools::export_steps`.
pub fn export_scripts_info(manager: &AutomationManager) -> Vec<ExportScriptInfo> {
    manager
        .scripts()
        .into_iter()
        .map(|s| ExportScriptInfo {
            path: s.path,
            state: match s.state {
                ScriptState::Ready => ScriptReadyState::Ready,
                ScriptState::Running => ScriptReadyState::Running,
                _ => ScriptReadyState::Other,
            },
            filters: s
                .info
                .filters
                .into_iter()
                .map(|f| ScriptFilterInfo {
                    name: f.name,
                    description: f.description,
                    priority: f.priority,
                    has_config: f.has_config,
                })
                .collect(),
        })
        .collect()
}

/// Runs the export filters of the scripts that were loaded when it was made.
pub struct AutomationExportFilterRunner {
    scripts: Vec<(String, Arc<LuaScriptHost>)>,
}

impl AutomationExportFilterRunner {
    pub fn new(manager: &AutomationManager) -> Self {
        let scripts = manager
            .scripts()
            .into_iter()
            .filter_map(|script| {
                let host = Arc::clone(manager.host(&script.path)?);
                Some((script.path, host))
            })
            .collect();
        Self { scripts }
    }

    fn find(&self, script_file: &str, filter_name: &str) -> Option<(i32, &Arc<LuaScriptHost>)> {
        self.scripts
            .iter()
            .filter(|(path, _)| path == script_file || script_file_name(path) == script_file)
            .filter(|(_, host)| {
                matches!(
                    host.state(),
                    ScriptHostState::Ready | ScriptHostState::Running
                )
            })
            .find_map(|(_, host)| {
                let filters = host.info().filters;
                let at = filters.iter().position(|f| f.name == filter_name)?;
                Some((i32::try_from(at).ok()?, host))
            })
    }

    fn busy(&self) -> bool {
        (self.scripts.iter()).any(|(_, host)| host.state() == ScriptHostState::Running)
    }

    /// A script that was just told to stop needs a moment.
    fn wait_until_idle(&self, cancel: &AtomicBool) -> Result<(), ExportFilterError> {
        let until = Instant::now() + BUSY_PATIENCE;
        while self.busy() {
            if cancel.load(Ordering::Acquire) {
                return Err(ExportFilterError::Cancelled);
            }
            if Instant::now() >= until {
                return Err(ExportFilterError::Busy);
            }
            std::thread::sleep(CANCEL_POLL_INTERVAL);
        }
        Ok(())
    }

    /// Asks a filter for the dialog that holds its settings. Waits for the script, so call it off the
    /// UI thread.
    pub fn filter_dialog(
        &self,
        script_file: &str,
        filter_name: &str,
        document: &SubtitleDocument,
        cancel: &AtomicBool,
    ) -> Result<DialogRequest, ExportFilterError> {
        let mut session = DocumentSession::new(document.clone(), false);
        let snapshot =
            snapshot_for_macro(&mut session).map_err(|_| ExportFilterError::NotApplied)?;
        self.wait_until_idle(cancel)?;
        let Some((filter_index, host)) = self.find(script_file, filter_name) else {
            return Err(ExportFilterError::NotApplied);
        };
        let dialog = ask_dialog(host, filter_index, &snapshot, cancel);
        let stopped = matches!(dialog, Err(ExportFilterError::Cancelled));
        if stopped && host.state() == ScriptHostState::Unavailable {
            host.restart();
        }
        dialog
    }
}

fn ask_dialog(
    host: &LuaScriptHost,
    filter_index: i32,
    snapshot: &MacroSnapshot,
    cancel: &AtomicBool,
) -> Result<DialogRequest, ExportFilterError> {
    if !host.filter_config(filter_index, snapshot) {
        return Err(ExportFilterError::Busy);
    }
    let (outcome, message) = wait_for(host, cancel);
    match (outcome, host.last_dialog()) {
        (RunOutcome::Ok, Some(dialog)) => Ok(dialog),
        (RunOutcome::Cancelled | RunOutcome::ForceStopped, _) => Err(ExportFilterError::Cancelled),
        _ if cancel.load(Ordering::Acquire) => Err(ExportFilterError::Cancelled),
        _ => Err(ExportFilterError::ScriptError(error_text(host, message))),
    }
}

fn has_settings(host: &LuaScriptHost, filter_index: i32) -> bool {
    let filters = host.info().filters;
    usize::try_from(filter_index)
        .ok()
        .and_then(|index| filters.get(index))
        .is_some_and(|filter| filter.has_config)
}

fn wait_for(host: &LuaScriptHost, cancel: &AtomicBool) -> (RunOutcome, String) {
    let mut cancel_sent = false;
    loop {
        if let Some(finished) = host.wait_finished(CANCEL_POLL_INTERVAL) {
            return finished;
        }
        if cancel.load(Ordering::Acquire) {
            if !cancel_sent {
                host.cancel();
                cancel_sent = true;
            } else if host.force_stop_available() {
                host.force_stop();
            }
        }
        if host.state() == ScriptHostState::Unavailable {
            return (RunOutcome::HelperLost, host.last_error());
        }
    }
}

fn error_text(host: &LuaScriptHost, message: String) -> String {
    if message.is_empty() {
        host.last_error()
    } else {
        message
    }
}

impl ExportFilterRunner for AutomationExportFilterRunner {
    fn is_available(&self, script_file: &str, filter_name: &str) -> bool {
        self.find(script_file, filter_name).is_some()
    }

    fn run_filter(
        &self,
        script_file: &str,
        filter_name: &str,
        document: &SubtitleDocument,
        settings: &ExportStepSettings,
        cancel: &AtomicBool,
    ) -> Result<ExportFilterOutput, ExportFilterError> {
        if cancel.load(Ordering::Acquire) {
            return Err(ExportFilterError::Cancelled);
        }

        let mut session = DocumentSession::new(document.clone(), false);
        let snapshot =
            snapshot_for_macro(&mut session).map_err(|_| ExportFilterError::NotApplied)?;
        self.wait_until_idle(cancel)?;
        let Some((filter_index, host)) = self.find(script_file, filter_name) else {
            return Err(ExportFilterError::NotApplied);
        };
        let dialog = if has_settings(host, filter_index) {
            match ask_dialog(host, filter_index, &snapshot, cancel) {
                Ok(dialog) => settings_dialog(&filter_settings(&dialog, settings)),
                Err(ExportFilterError::Cancelled) => return Err(ExportFilterError::Cancelled),
                Err(error) if host.state() == ScriptHostState::Unavailable => return Err(error),
                Err(_) => settings_dialog(settings),
            }
        } else {
            settings_dialog(settings)
        };
        if !host.run_filter(filter_index, &snapshot, &dialog) {
            return Err(ExportFilterError::Busy);
        }

        let (outcome, message) = wait_for(host, cancel);

        match outcome {
            RunOutcome::Cancelled | RunOutcome::ForceStopped => Err(ExportFilterError::Cancelled),
            RunOutcome::Ok => {
                let Some(result) = host.last_result() else {
                    return Err(ExportFilterError::NotApplied);
                };
                let lines_changed = if filter_name == KARAOKE_TEMPLATE_FILTER {
                    result.dialogues.iter().filter(|d| d.id == 0).count()
                } else {
                    0
                };
                apply_macro_result(&mut session, &snapshot, &result, filter_name, "")
                    .map_err(|_| ExportFilterError::NotApplied)?;
                Ok(ExportFilterOutput {
                    document: session.document().clone(),
                    lines_changed,
                    warnings: Vec::new(),
                })
            }
            RunOutcome::Failed | RunOutcome::HelperLost | RunOutcome::NotValid => {
                if cancel.load(Ordering::Acquire) {
                    return Err(ExportFilterError::Cancelled);
                }
                Err(ExportFilterError::ScriptError(error_text(host, message)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_dialog_maps_all_export_step_value_types() {
        let mut settings = ExportStepSettings::new();
        settings.insert("flag".to_owned(), ExportStepValue::Bool(true));
        settings.insert("count".to_owned(), ExportStepValue::Int(42));
        settings.insert("ratio".to_owned(), ExportStepValue::Float(1.5));
        settings.insert("label".to_owned(), ExportStepValue::Text("hi".to_owned()));

        let dialog = settings_dialog(&settings);
        assert_eq!(dialog.controls.len(), 4);

        let by_name = |name: &str| {
            dialog
                .controls
                .iter()
                .find(|c| c.name == name)
                .expect("control present")
        };
        assert_eq!(by_name("flag").kind, "checkbox");
        assert!(by_name("flag").checked);
        assert_eq!(by_name("count").kind, "intedit");
        assert_eq!(by_name("count").int_value, 42);
        assert_eq!(by_name("ratio").kind, "floatedit");
        assert!((by_name("ratio").number - 1.5).abs() < 1e-9);
        assert_eq!(by_name("label").kind, "edit");
        assert_eq!(by_name("label").text, "hi");
    }

    #[test]
    fn runner_reports_unavailable_and_honours_precancel() {
        let manager = AutomationManager::new("/nonexistent/hikari-lua-helper", "");
        let runner = AutomationExportFilterRunner::new(&manager);
        assert!(!runner.is_available("missing.lua", "Filter"));

        let doc = SubtitleDocument::new(hikari_ass::load_ass(b"").document);
        let settings = ExportStepSettings::new();
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            runner
                .run_filter("missing.lua", "Filter", &doc, &settings, &cancelled)
                .err(),
            Some(ExportFilterError::Cancelled)
        );
        let active = AtomicBool::new(false);
        assert_eq!(
            runner
                .run_filter("missing.lua", "Filter", &doc, &settings, &active)
                .err(),
            Some(ExportFilterError::NotApplied)
        );
    }
}
