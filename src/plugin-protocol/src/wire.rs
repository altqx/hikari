use crate::manifest::TrustTier;
use crate::rpc::PluginRpcError;
use hikari_helper_framing::{Header, Outcome, encode, kind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

pub const PROTOCOL_VERSION: u32 = 1;

/// What one plugin may hold.
pub const MAX_PLUGIN_MEMORY_BYTES: usize = 2 * 1024 * 1024 * 1024;

/// Events that go straight to the plugin they are about, not through the Hikari API.
pub const PLUGIN_EVENTS: [&str; 7] = [
    "panel.event",
    "dialog.event",
    "quick_pick.event",
    "input_box.event",
    "program.output",
    "program.exited",
    "plugin_settings.changed",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HostRequest {
    Load {
        plugin_id: String,
        version: String,
        wasm_path: PathBuf,
        cwasm_path: Option<PathBuf>,
        plugin_dir: Option<PathBuf>,
        locale: String,
        tier: TrustTier,
        settings_json: String,
        memory_cap_bytes: usize,
        #[serde(default)]
        background: bool,
    },
    RunCommand {
        plugin_id: String,
        id: String,
        #[serde(default)]
        args_json: String,
        #[serde(default)]
        context_json: String,
    },
    OnEvent {
        plugin_id: String,
        name: String,
        data_json: String,
    },
    OnTimer {
        plugin_id: String,
        id: u64,
        last: bool,
    },
    ProvideCompletion {
        plugin_id: String,
        request_json: String,
    },
    ProvideHover {
        plugin_id: String,
        request_json: String,
    },
    ExportFormat {
        plugin_id: String,
        id: String,
        snapshot_json: String,
        options_json: String,
    },
    ImportFormat {
        plugin_id: String,
        id: String,
        bytes_b64: String,
        filename: String,
    },
    MemoryStats,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostReply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The call broke the plugin's code off halfway, so it can't be called again before a new start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub broken_off: bool,
}

impl HostReply {
    pub fn ok(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
            broken_off: false,
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(error.into()),
            broken_off: false,
        }
    }

    pub fn broken_off(error: impl Into<String>) -> Self {
        Self {
            broken_off: true,
            ..Self::err(error)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "service", rename_all = "snake_case")]
pub enum ServiceCall {
    ApiCall {
        operation: String,
        params_json: String,
    },
    Notify {
        level: String,
        toast: bool,
        text: String,
    },
    SettingGet {
        id: String,
    },
    SettingSet {
        id: String,
        value_json: String,
    },
    Subscribe {
        event: String,
    },
    TimerSchedule {
        id: u64,
        ms: u32,
        repeating: bool,
    },
    TimerCancel {
        id: u64,
    },
    JobBegin {
        id: u64,
        title: String,
        cancellable: bool,
    },
    JobProgress {
        id: u64,
        fraction: f64,
        text: String,
    },
    JobCancelled {
        id: u64,
    },
    EditLock,
    EditUnlock,
    PanelRender {
        panel_id: String,
        tree_json: String,
    },
    DialogShow {
        dialog_id: String,
        spec_json: String,
    },
    DialogAsk {
        dialog_id: String,
        spec_json: String,
    },
    QuickPick {
        spec_json: String,
    },
    InputBox {
        spec_json: String,
    },
    FilesCall {
        operation: String,
        params_json: String,
    },
    NetCall {
        operation: String,
        params_json: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServiceReply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_json: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PluginRpcError>,
}

impl ServiceReply {
    pub fn done() -> Self {
        Self::value(&Value::Object(Default::default()))
    }

    pub fn value(value: &Value) -> Self {
        Self {
            ok: true,
            payload_json: Some(value.to_string()),
            error: None,
        }
    }

    pub fn refused(error: PluginRpcError) -> Self {
        Self {
            ok: false,
            payload_json: None,
            error: Some(error),
        }
    }
}

pub fn encode_request_frame(
    session: u64,
    run: u64,
    request: u64,
    body: &HostRequest,
) -> Option<Vec<u8>> {
    let payload = serde_json::to_vec(body).ok()?;
    let header = Header {
        kind: kind::REQUEST,
        code: 0,
        session,
        run,
        request,
    };
    encode(&header, &payload)
}

pub fn encode_cancel_frame(session: u64, run: u64, request: u64) -> Vec<u8> {
    let header = Header {
        kind: kind::CANCEL,
        code: 0,
        session,
        run,
        request,
    };
    encode(&header, &[]).expect("empty cancel frame fits MAX_PAYLOAD")
}

pub fn encode_reply_frame(req: Header, outcome: Outcome, reply: &HostReply) -> Option<Vec<u8>> {
    let payload = serde_json::to_vec(reply).ok()?;
    let header = Header {
        kind: kind::TERMINAL,
        code: outcome as u16,
        session: req.session,
        run: req.run,
        request: req.request,
    };
    encode(&header, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_helper_framing::Decoder;

    #[test]
    fn request_and_cancel_frames_round_trip() {
        let req = HostRequest::RunCommand {
            plugin_id: "com.example.hello".into(),
            id: "greet".into(),
            args_json: r#"{"name":"Ana"}"#.into(),
            context_json: "{}".into(),
        };
        let bytes = encode_request_frame(1, 2, 3, &req).unwrap();
        let cancel = encode_cancel_frame(1, 2, 3);
        let mut decoder = Decoder::new();
        decoder.feed(&bytes);
        decoder.feed(&cancel);

        let f1 = decoder.take_frame().unwrap();
        assert_eq!(f1.header.kind, kind::REQUEST);
        assert_eq!(f1.header.request, 3);
        let decoded: HostRequest = serde_json::from_slice(decoder.payload(&f1)).unwrap();
        assert_eq!(decoded, req);

        let f2 = decoder.take_frame().unwrap();
        assert_eq!(f2.header.kind, kind::CANCEL);
        assert_eq!(f2.header.request, 3);
    }
}
