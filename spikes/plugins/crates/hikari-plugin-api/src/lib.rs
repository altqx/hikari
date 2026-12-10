//! Guest SDK for HikariSub plugins compiled to `wasm32-wasip2`.

pub mod wit {
    #![allow(clippy::all)]
    wit_bindgen::generate!({
        world: "plugin",
        path: "../../wit/hikari-plugin.wit",
        pub_export_macro: true,
        export_macro_name: "export_wit_plugin",
    });
}

pub use wit::hikari::plugin::{
    api as wit_api, edit_lock, events, files, i18n as wit_i18n, jobs, net, notify,
    settings as wit_settings, timers, types, ui,
};
pub use wit::{Guest, export_wit_plugin};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub data_json: Option<String>,
}

impl From<types::ApiError> for ApiError {
    fn from(e: types::ApiError) -> Self {
        Self {
            code: e.code,
            message: e.message,
            data_json: e.data_json,
        }
    }
}

pub fn call_json(operation: &str, params: &Value) -> Result<Value, ApiError> {
    let raw = wit_api::call(operation, &params.to_string()).map_err(ApiError::from)?;
    serde_json::from_str(&raw).map_err(|e| ApiError {
        code: "invalid_json".into(),
        message: e.to_string(),
        data_json: None,
    })
}

pub fn call<P: Serialize, R: DeserializeOwned>(operation: &str, params: &P) -> Result<R, ApiError> {
    let payload = serde_json::to_string(params).map_err(|e| ApiError {
        code: "encode_error".into(),
        message: e.to_string(),
        data_json: None,
    })?;
    let raw = wit_api::call(operation, &payload).map_err(ApiError::from)?;
    serde_json::from_str(&raw).map_err(|e| ApiError {
        code: "decode_error".into(),
        message: e.to_string(),
        data_json: None,
    })
}

pub fn t(key: &str, args: &[&str]) -> String {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    wit_i18n::t(key, &owned)
}

pub fn setting(id: &str) -> Option<Value> {
    let raw = wit_settings::get(id)?;
    serde_json::from_str(&raw).ok()
}

pub fn set_setting(id: &str, value: &Value) -> Result<(), String> {
    wit_settings::set(id, &value.to_string())
}

pub fn subscribe(event_name: &str) -> Result<(), String> {
    events::subscribe(event_name)
}

/// Builder for the flat arena-indexed `ui::WidgetTree` required by WIT `hikari:plugin@1.0.0`.
#[derive(Default)]
pub struct WidgetTreeBuilder {
    nodes: Vec<ui::WidgetNode>,
    menu: Vec<ui::MenuItem>,
    drop: bool,
}

impl WidgetTreeBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, id: Option<&str>, kind: ui::WidgetKind) -> u32 {
        let index = self.nodes.len() as u32;
        self.nodes.push(ui::WidgetNode {
            id: id.map(str::to_owned),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind,
        });
        index
    }

    pub fn with_menu(mut self, menu: Vec<ui::MenuItem>) -> Self {
        self.menu = menu;
        self
    }

    pub fn with_drop(mut self, drop: bool) -> Self {
        self.drop = drop;
        self
    }

    pub fn finish(self, root: u32) -> ui::WidgetTree {
        ui::WidgetTree {
            nodes: self.nodes,
            root,
            menu: self.menu,
            drop: self.drop,
        }
    }
}
