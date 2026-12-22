use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_lua_protocol::{DialogControl, DialogRequest, ScriptState};
use hikari_tools::export_steps::{
    ExportFilterError, ExportFilterOutput, ExportFilterRunner, ExportScriptInfo,
    ExportStepSettings, ExportStepValue, ScriptFilterInfo, ScriptReadyState,
};

const KARAOKE_TEMPLATE_FILTER: &str = "Karaoke template";

use crate::macro_transaction::{apply_macro_result, snapshot_for_macro};
use crate::manager::AutomationManager;
use crate::registry::{is_builtin_script, script_file_name};
use crate::script_host::{LuaScriptHost, RunOutcome, ScriptHostState};

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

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

fn find_filter_target(
    manager: &AutomationManager,
    script_file: &str,
    filter_name: &str,
) -> Option<(String, i32, Arc<LuaScriptHost>)> {
    for status in manager.scripts() {
        let matches_script = script_file_name(&status.path) == script_file
            || (is_builtin_script(script_file) && status.path == script_file);
        if !matches_script {
            continue;
        }
        if !matches!(status.state, ScriptState::Ready | ScriptState::Running) {
            continue;
        }
        let Some(pos) = status
            .info
            .filters
            .iter()
            .position(|f| f.name == filter_name)
        else {
            continue;
        };
        let host = manager.host(&status.path)?;
        return Some((status.path, pos as i32, Arc::clone(host)));
    }
    None
}

/// L0 [`ExportFilterRunner`] adapter backed by a shared [`AutomationManager`].
pub struct AutomationExportFilterRunner {
    manager: Arc<Mutex<AutomationManager>>,
}

impl AutomationExportFilterRunner {
    pub fn new(manager: Arc<Mutex<AutomationManager>>) -> Self {
        Self { manager }
    }
}

impl ExportFilterRunner for AutomationExportFilterRunner {
    fn is_available(&self, script_file: &str, filter_name: &str) -> bool {
        let manager = self.manager.lock().unwrap_or_else(PoisonError::into_inner);
        find_filter_target(&manager, script_file, filter_name).is_some()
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
        let dialog = settings_dialog(settings);

        let host = {
            let manager = self.manager.lock().unwrap_or_else(PoisonError::into_inner);
            let Some((script_path, filter_index, host)) =
                find_filter_target(&manager, script_file, filter_name)
            else {
                return Err(ExportFilterError::NotApplied);
            };
            if manager.busy() || host.state() != ScriptHostState::Ready {
                return Err(ExportFilterError::Busy);
            }
            if !manager.run_filter(&script_path, filter_index, &snapshot, &dialog) {
                return Err(ExportFilterError::Busy);
            }
            host
        };

        let mut cancel_sent = false;
        let (outcome, message) = loop {
            if let Some(finished) = host.wait_finished(CANCEL_POLL_INTERVAL) {
                break finished;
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
                break (RunOutcome::HelperLost, host.last_error());
            }
        };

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
                let detail = if message.is_empty() {
                    host.last_error()
                } else {
                    message
                };
                Err(ExportFilterError::ScriptError(detail))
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
        let manager = Arc::new(Mutex::new(AutomationManager::new(
            "/nonexistent/hikari-lua-helper",
            "",
        )));
        let runner = AutomationExportFilterRunner::new(Arc::clone(&manager));
        assert!(!runner.is_available("missing.lua", "Filter"));
        assert!(export_scripts_info(&manager.lock().unwrap()).is_empty());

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
