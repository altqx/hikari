use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::ServiceCall;

use crate::widget_json::{dialog_json, panel_tree_json};
use crate::wit::hikari::plugin::types::{ApiError, LogLevel};
use crate::wit::hikari::plugin::ui::{DialogSpec, WidgetTree};

/// Answers what a plugin asks of HikariSub, with the JSON the plugin gets.
pub trait AnswerCalls: Send {
    fn answer(&mut self, call: &ServiceCall) -> Result<String, PluginRpcError>;
}

/// Turns every host function a plugin calls into a [`ServiceCall`].
pub struct ServiceCallbacks(pub Box<dyn AnswerCalls>);

fn log_level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "info",
        LogLevel::Warning => "warning",
        LogLevel::Error => "error",
    }
}

fn refusal(error: PluginRpcError) -> ApiError {
    ApiError {
        code: error.kind,
        message: error.message,
        data_json: error.data.map(|data| data.to_string()),
    }
}

impl ServiceCallbacks {
    fn text(&mut self, call: &ServiceCall) -> Result<String, String> {
        self.0.answer(call).map_err(|error| error.message)
    }

    fn done(&mut self, call: &ServiceCall) -> Result<(), String> {
        self.text(call).map(|_| ())
    }

    pub(crate) fn api_call(
        &mut self,
        operation: &str,
        params_json: &str,
    ) -> Result<String, ApiError> {
        self.0
            .answer(&ServiceCall::ApiCall {
                operation: operation.to_owned(),
                params_json: params_json.to_owned(),
            })
            .map_err(refusal)
    }

    pub(crate) fn notify(&mut self, level: LogLevel, toast: bool, text: &str) {
        let _ = self.0.answer(&ServiceCall::Notify {
            level: log_level_name(level).to_owned(),
            toast,
            text: text.to_owned(),
        });
    }

    pub(crate) fn setting_get(&mut self, id: &str) -> Option<String> {
        self.0
            .answer(&ServiceCall::SettingGet { id: id.to_owned() })
            .ok()
    }

    pub(crate) fn setting_set(&mut self, id: &str, value_json: &str) -> Result<(), String> {
        self.done(&ServiceCall::SettingSet {
            id: id.to_owned(),
            value_json: value_json.to_owned(),
        })
    }

    pub(crate) fn timer_schedule(
        &mut self,
        id: u64,
        ms: u32,
        repeating: bool,
    ) -> Result<(), String> {
        self.done(&ServiceCall::TimerSchedule { id, ms, repeating })
    }

    pub(crate) fn timer_cancel(&mut self, id: u64) {
        let _ = self.0.answer(&ServiceCall::TimerCancel { id });
    }

    pub(crate) fn job_begin(
        &mut self,
        id: u64,
        title: &str,
        cancellable: bool,
    ) -> Result<(), String> {
        self.done(&ServiceCall::JobBegin {
            id,
            title: title.to_owned(),
            cancellable,
        })
    }

    pub(crate) fn job_progress(
        &mut self,
        id: u64,
        fraction: f64,
        text: &str,
    ) -> Result<(), String> {
        self.done(&ServiceCall::JobProgress {
            id,
            fraction: if fraction.is_finite() { fraction } else { -1.0 },
            text: text.to_owned(),
        })
    }

    pub(crate) fn job_cancelled(&mut self, id: u64) -> bool {
        self.0
            .answer(&ServiceCall::JobCancelled { id })
            .is_ok_and(|answer| answer == "true")
    }

    pub(crate) fn edit_lock(&mut self) -> Result<(), String> {
        self.done(&ServiceCall::EditLock)
    }

    pub(crate) fn edit_unlock(&mut self) {
        let _ = self.0.answer(&ServiceCall::EditUnlock);
    }

    pub(crate) fn subscribe(&mut self, event: &str) -> Result<(), String> {
        self.done(&ServiceCall::Subscribe {
            event: event.to_owned(),
        })
    }

    pub(crate) fn panel_render(&mut self, panel_id: &str, tree: &WidgetTree) -> Result<(), String> {
        self.done(&ServiceCall::PanelRender {
            panel_id: panel_id.to_owned(),
            tree_json: panel_tree_json(tree)?.to_string(),
        })
    }

    pub(crate) fn dialog_show(&mut self, dialog_id: &str, spec: &DialogSpec) -> Result<(), String> {
        self.done(&ServiceCall::DialogShow {
            dialog_id: dialog_id.to_owned(),
            spec_json: dialog_json(spec)?.to_string(),
        })
    }

    pub(crate) fn dialog_ask(
        &mut self,
        dialog_id: &str,
        spec: &DialogSpec,
    ) -> Result<String, String> {
        self.text(&ServiceCall::DialogAsk {
            dialog_id: dialog_id.to_owned(),
            spec_json: dialog_json(spec)?.to_string(),
        })
    }

    pub(crate) fn quick_pick(&mut self, spec_json: &str) -> Result<String, String> {
        self.text(&ServiceCall::QuickPick {
            spec_json: spec_json.to_owned(),
        })
    }

    pub(crate) fn input_box(&mut self, spec_json: &str) -> Result<String, String> {
        self.text(&ServiceCall::InputBox {
            spec_json: spec_json.to_owned(),
        })
    }

    pub(crate) fn files_call(
        &mut self,
        operation: &str,
        params_json: &str,
    ) -> Result<String, String> {
        self.text(&ServiceCall::FilesCall {
            operation: operation.to_owned(),
            params_json: params_json.to_owned(),
        })
    }

    pub(crate) fn net_call(
        &mut self,
        operation: &str,
        params_json: &str,
    ) -> Result<String, String> {
        self.text(&ServiceCall::NetCall {
            operation: operation.to_owned(),
            params_json: params_json.to_owned(),
        })
    }
}
