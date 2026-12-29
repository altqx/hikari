pub use serde;
pub use serde_json::{self, Value, json};

#[allow(clippy::too_many_arguments)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../../src/plugin-protocol/wit/hikari-plugin.wit",
        world: "plugin",
        pub_export_macro: true,
        export_macro_name: "export_wit_plugin",
    });
}

pub use bindings::Guest;
pub use bindings::hikari::plugin::types::{ApiError, InitContext, LogLevel, Tier};
pub use bindings::hikari::plugin::{
    api as raw_api, edit_lock, events, files, i18n, jobs, net, notify as raw_notify, settings,
    timers, ui,
};

/// Calls any operation from the frozen HikariSub API v1 surface.
pub fn call(operation: &str, params: Value) -> Result<Value, ApiError> {
    let raw = raw_api::call(operation, &params.to_string())?;
    serde_json::from_str(&raw).map_err(|e| ApiError {
        code: "invalid_response".to_owned(),
        message: e.to_string(),
        data_json: None,
    })
}

pub struct DocumentLines {
    pub revision: u64,
    pub lines: Vec<Value>,
}

pub fn document_lines() -> Result<DocumentLines, ApiError> {
    const LINES_A_PAGE: usize = 5_000;
    let mut read = DocumentLines {
        revision: 0,
        lines: Vec::new(),
    };
    loop {
        let mut page = call(
            "lines.list",
            json!({ "offset": read.lines.len(), "limit": LINES_A_PAGE }),
        )?;
        let revision = page["revision"].as_u64().unwrap_or_default();
        if !read.lines.is_empty() && revision != read.revision {
            read.lines.clear();
            continue;
        }
        read.revision = revision;
        let Value::Array(lines) = page["lines"].take() else {
            return Ok(read);
        };
        let last = lines.len() < LINES_A_PAGE;
        read.lines.extend(lines);
        if last {
            return Ok(read);
        }
    }
}

pub fn notify_info(toast: bool, text: &str) {
    raw_notify::notify(LogLevel::Info, toast, text);
}

pub fn notify_warning(toast: bool, text: &str) {
    raw_notify::notify(LogLevel::Warning, toast, text);
}

pub fn notify_error(toast: bool, text: &str) {
    raw_notify::notify(LogLevel::Error, toast, text);
}

#[doc(hidden)]
pub fn log_panics() {
    std::panic::set_hook(Box::new(|panic| notify_error(false, &panic.to_string())));
}

/// High-level trait implemented by HikariSub WebAssembly plugins.
pub trait HikariPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn run_command(_id: &str, _args: Value, _context: Value) -> Result<Value, String> {
        Err("unknown command".to_owned())
    }

    fn on_event(_name: &str, _data: Value) -> Result<(), String> {
        Ok(())
    }

    fn on_timer(_id: u64, _last: bool) -> Result<(), String> {
        Ok(())
    }

    fn provide_completion(_request: Value) -> Result<Option<Value>, String> {
        Ok(None)
    }

    fn provide_hover(_request: Value) -> Result<Option<Value>, String> {
        Ok(None)
    }

    fn export_format(_id: &str, _snapshot: Value, _options: Value) -> Result<Vec<u8>, String> {
        Err("unsupported export format".to_owned())
    }

    fn import_format(_id: &str, _bytes: Vec<u8>, _filename: &str) -> Result<Value, String> {
        Err("unsupported import format".to_owned())
    }
}

#[macro_export]
macro_rules! export_plugin {
    ($plugin_ty:ty) => {
        struct __HikariWitGuest;

        impl $crate::Guest for __HikariWitGuest {
            fn init(ctx: $crate::InitContext) -> Result<Vec<String>, String> {
                $crate::log_panics();
                <$plugin_ty as $crate::HikariPlugin>::init(ctx)
            }

            fn run_command(
                id: String,
                args_json: String,
                context_json: String,
            ) -> Result<String, String> {
                let args = if args_json.trim().is_empty() {
                    $crate::Value::Object(Default::default())
                } else {
                    $crate::serde_json::from_str(&args_json).map_err(|e| e.to_string())?
                };
                let context = if context_json.trim().is_empty() {
                    $crate::Value::Object(Default::default())
                } else {
                    $crate::serde_json::from_str(&context_json).map_err(|e| e.to_string())?
                };
                let result =
                    <$plugin_ty as $crate::HikariPlugin>::run_command(&id, args, context)?;
                Ok(result.to_string())
            }

            fn on_event(name: String, data_json: String) -> Result<(), String> {
                let data = if data_json.trim().is_empty() {
                    $crate::Value::Null
                } else {
                    $crate::serde_json::from_str(&data_json).map_err(|e| e.to_string())?
                };
                <$plugin_ty as $crate::HikariPlugin>::on_event(&name, data)
            }

            fn on_timer(id: u64, last: bool) -> Result<(), String> {
                <$plugin_ty as $crate::HikariPlugin>::on_timer(id, last)
            }

            fn provide_completion(request_json: String) -> Result<Option<String>, String> {
                let req = $crate::serde_json::from_str(&request_json).map_err(|e| e.to_string())?;
                Ok(<$plugin_ty as $crate::HikariPlugin>::provide_completion(req)?
                    .map(|v| v.to_string()))
            }

            fn provide_hover(request_json: String) -> Result<Option<String>, String> {
                let req = $crate::serde_json::from_str(&request_json).map_err(|e| e.to_string())?;
                Ok(<$plugin_ty as $crate::HikariPlugin>::provide_hover(req)?
                    .map(|v| v.to_string()))
            }

            fn export_format(
                id: String,
                snapshot_json: String,
                options_json: String,
            ) -> Result<Vec<u8>, String> {
                let snapshot =
                    $crate::serde_json::from_str(&snapshot_json).map_err(|e| e.to_string())?;
                let options = if options_json.trim().is_empty() {
                    $crate::Value::Object(Default::default())
                } else {
                    $crate::serde_json::from_str(&options_json).map_err(|e| e.to_string())?
                };
                <$plugin_ty as $crate::HikariPlugin>::export_format(&id, snapshot, options)
            }

            fn import_format(
                id: String,
                bytes: Vec<u8>,
                filename: String,
            ) -> Result<String, String> {
                let res =
                    <$plugin_ty as $crate::HikariPlugin>::import_format(&id, bytes, &filename)?;
                Ok(res.to_string())
            }
        }

        $crate::bindings::export_wit_plugin!(__HikariWitGuest with_types_in $crate::bindings);
    };
}
