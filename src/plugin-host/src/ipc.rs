use crate::i18n::PluginCatalog;
use crate::wit::hikari::plugin::types::{ApiError, LogLevel, Tier};
use crate::wit::hikari::plugin::ui::{DialogSpec, WidgetTree};
use crate::{
    DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, HostError, PluginInstance, PluginPermissions,
    SharedEngine, read_proc_memory_kb,
};
use hikari_helper_framing::{Decoder, Header, Outcome, encode, kind};
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_protocol::wire::{
    HostReply, HostRequest, ServiceCall, ServiceReply, encode_reply_frame,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

fn to_wit_tier(tier: TrustTier) -> Tier {
    match tier {
        TrustTier::Restricted => Tier::Restricted,
        TrustTier::Unrestricted => Tier::Unrestricted,
    }
}

fn log_level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "info",
        LogLevel::Warning => "warning",
        LogLevel::Error => "error",
    }
}

struct IpcCallbacks {
    stdout: Arc<Mutex<Box<dyn Write + Send>>>,
    service_rx: Arc<Mutex<mpsc::Receiver<(u64, ServiceReply)>>>,
    next_call_id: Arc<AtomicU64>,
    session: u64,
    run: u64,
    local_settings: HashMap<String, String>,
    bidirectional: bool,
}

impl IpcCallbacks {
    fn roundtrip(&self, call: &ServiceCall) -> Result<ServiceReply, String> {
        if !self.bidirectional {
            return Err("host service bridge unavailable".into());
        }
        let call_id = self.next_call_id.fetch_add(1, Ordering::Relaxed);
        let payload = serde_json::to_vec(call).map_err(|e| e.to_string())?;
        let header = Header {
            kind: kind::REQUEST,
            code: 0,
            session: self.session,
            run: self.run,
            request: call_id,
        };
        let frame = encode(&header, &payload).ok_or_else(|| "service call too large".to_owned())?;
        {
            let mut out = self.stdout.lock().unwrap();
            out.write_all(&frame).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
        let rx = self.service_rx.lock().unwrap();
        loop {
            let (id, reply) = rx
                .recv()
                .map_err(|_| "parent closed while waiting for service reply".to_owned())?;
            if id == call_id {
                return Ok(reply);
            }
        }
    }
}

impl HostCallbacks for IpcCallbacks {
    fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        let reply = self
            .roundtrip(&ServiceCall::ApiCall {
                operation: operation.to_owned(),
                params_json: params_json.to_owned(),
            })
            .map_err(|message| ApiError {
                code: "ipc_error".into(),
                message,
                data_json: None,
            })?;
        if reply.ok {
            Ok(reply.payload_json.unwrap_or_else(|| "{}".into()))
        } else if let Some(err) = reply.error {
            Err(ApiError {
                code: err.kind,
                message: err.message,
                data_json: None,
            })
        } else {
            Err(ApiError {
                code: "error".into(),
                message: "service call failed".into(),
                data_json: None,
            })
        }
    }

    fn notify(&mut self, level: LogLevel, toast: bool, text: &str) {
        let _ = self.roundtrip(&ServiceCall::Notify {
            level: log_level_name(level).to_owned(),
            toast,
            text: text.to_owned(),
        });
    }

    fn setting_get(&mut self, id: &str) -> Option<String> {
        if let Some(val) = self.local_settings.get(id) {
            return Some(val.clone());
        }
        let reply = self
            .roundtrip(&ServiceCall::SettingGet { id: id.to_owned() })
            .ok()?;
        reply.ok.then_some(reply.payload_json).flatten()
    }

    fn setting_set(&mut self, id: &str, value_json: &str) -> Result<(), String> {
        self.local_settings
            .insert(id.to_owned(), value_json.to_owned());
        if self.bidirectional {
            let reply = self.roundtrip(&ServiceCall::SettingSet {
                id: id.to_owned(),
                value_json: value_json.to_owned(),
            })?;
            if !reply.ok {
                return Err(reply
                    .error
                    .map_or_else(|| "setting.set refused".into(), |e| e.message));
            }
        }
        Ok(())
    }

    fn timer_schedule(&mut self, id: u64, ms: u32, repeating: bool) -> Result<(), String> {
        let reply = self.roundtrip(&ServiceCall::TimerSchedule { id, ms, repeating })?;
        if reply.ok {
            Ok(())
        } else {
            Err(reply
                .error
                .map_or_else(|| "timer refused".into(), |e| e.message))
        }
    }

    fn timer_cancel(&mut self, id: u64) {
        let _ = self.roundtrip(&ServiceCall::TimerCancel { id });
    }

    fn subscribe(&mut self, event: &str) -> Result<(), String> {
        if !self.bidirectional {
            return Ok(());
        }
        let reply = self.roundtrip(&ServiceCall::Subscribe {
            event: event.to_owned(),
        })?;
        if reply.ok {
            Ok(())
        } else {
            Err(reply
                .error
                .map_or_else(|| "subscribe refused".into(), |e| e.message))
        }
    }

    fn panel_render(&mut self, panel_id: &str, _tree: &WidgetTree) -> Result<(), String> {
        if !self.bidirectional {
            return Ok(());
        }
        let reply = self.roundtrip(&ServiceCall::PanelRender {
            panel_id: panel_id.to_owned(),
            tree_json: "{}".into(),
        })?;
        if reply.ok {
            Ok(())
        } else {
            Err(reply
                .error
                .map_or_else(|| "panel.render refused".into(), |e| e.message))
        }
    }

    fn dialog_show(&mut self, dialog_id: &str, _spec: &DialogSpec) -> Result<(), String> {
        if !self.bidirectional {
            return Ok(());
        }
        let reply = self.roundtrip(&ServiceCall::DialogShow {
            dialog_id: dialog_id.to_owned(),
            spec_json: "{}".into(),
        })?;
        if reply.ok {
            Ok(())
        } else {
            Err(reply
                .error
                .map_or_else(|| "dialog.show refused".into(), |e| e.message))
        }
    }

    fn dialog_ask(&mut self, dialog_id: &str, _spec: &DialogSpec) -> Result<String, String> {
        let reply = self.roundtrip(&ServiceCall::DialogAsk {
            dialog_id: dialog_id.to_owned(),
            spec_json: "{}".into(),
        })?;
        if reply.ok {
            Ok(reply.payload_json.unwrap_or_else(|| "{}".into()))
        } else {
            Err(reply
                .error
                .map_or_else(|| "dialog.ask refused".into(), |e| e.message))
        }
    }

    fn quick_pick(&mut self, spec_json: &str) -> Result<String, String> {
        let reply = self.roundtrip(&ServiceCall::QuickPick {
            spec_json: spec_json.to_owned(),
        })?;
        if reply.ok {
            Ok(reply.payload_json.unwrap_or_else(|| "null".into()))
        } else {
            Err(reply
                .error
                .map_or_else(|| "quick_pick refused".into(), |e| e.message))
        }
    }

    fn input_box(&mut self, spec_json: &str) -> Result<String, String> {
        let reply = self.roundtrip(&ServiceCall::InputBox {
            spec_json: spec_json.to_owned(),
        })?;
        if reply.ok {
            Ok(reply.payload_json.unwrap_or_else(|| "null".into()))
        } else {
            Err(reply
                .error
                .map_or_else(|| "input_box refused".into(), |e| e.message))
        }
    }

    fn files_call(&mut self, operation: &str, params_json: &str) -> Result<String, String> {
        let reply = self.roundtrip(&ServiceCall::FilesCall {
            operation: operation.to_owned(),
            params_json: params_json.to_owned(),
        })?;
        if reply.ok {
            Ok(reply.payload_json.unwrap_or_else(|| "{}".into()))
        } else {
            Err(reply
                .error
                .map_or_else(|| "files call refused".into(), |e| e.message))
        }
    }

    fn net_call(&mut self, operation: &str, params_json: &str) -> Result<String, String> {
        let reply = self.roundtrip(&ServiceCall::NetCall {
            operation: operation.to_owned(),
            params_json: params_json.to_owned(),
        })?;
        if reply.ok {
            Ok(reply.payload_json.unwrap_or_else(|| "{}".into()))
        } else {
            Err(reply
                .error
                .map_or_else(|| "net call refused".into(), |e| e.message))
        }
    }
}

fn parse_settings_map(raw: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) {
        for (k, v) in map {
            out.insert(k, v.to_string());
        }
    }
    out
}

fn host_error_reply(err: HostError) -> (Outcome, HostReply) {
    match err {
        HostError::Stopped => (Outcome::Cancelled, HostReply::err("stopped")),
        other => (Outcome::Failed, HostReply::err(other.to_string())),
    }
}

pub fn run_stdio_server(bidirectional: bool) -> Result<(), String> {
    let stdin = Box::new(std::io::stdin());
    let stdout: Box<dyn Write + Send> = Box::new(std::io::stdout());
    run_server(stdin, stdout, bidirectional)
}

pub fn run_server(
    mut reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    bidirectional: bool,
) -> Result<(), String> {
    let engine = SharedEngine::new().map_err(|e| e.to_string())?;
    let cancel_engine = engine.clone();
    let stdout = Arc::new(Mutex::new(writer));
    let next_call_id = Arc::new(AtomicU64::new(1));

    let (req_tx, req_rx) = mpsc::sync_channel::<(Header, Vec<u8>)>(64);
    let (svc_tx, svc_rx) = mpsc::channel::<(u64, ServiceReply)>();
    let svc_rx = Arc::new(Mutex::new(svc_rx));

    let reader_thread = thread::spawn(move || {
        let mut decoder = Decoder::new();
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    decoder.feed(&buf[..n]);
                    while let Some(frame) = decoder.take_frame() {
                        match frame.header.kind {
                            kind::CANCEL => cancel_engine.increment_epoch(),
                            kind::TERMINAL => {
                                if let Ok(reply) =
                                    serde_json::from_slice::<ServiceReply>(decoder.payload(&frame))
                                {
                                    let _ = svc_tx.send((frame.header.request, reply));
                                }
                            }
                            kind::REQUEST => {
                                let payload = decoder.payload(&frame).to_vec();
                                if req_tx.send((frame.header, payload)).is_err() {
                                    return;
                                }
                            }
                            _ => {}
                        }
                    }
                    if decoder.failed() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut plugins: HashMap<String, PluginInstance> = HashMap::new();

    for (header, payload) in req_rx {
        let parsed: Result<HostRequest, _> = serde_json::from_slice(&payload);
        let (outcome, reply) = match parsed {
            Ok(HostRequest::Shutdown) => {
                send_reply(&stdout, header, Outcome::Ok, &HostReply::ok(json!({})))?;
                break;
            }
            Ok(HostRequest::Load {
                plugin_id,
                version,
                wasm_path,
                cwasm_path,
                plugin_dir,
                locale,
                tier,
                settings_json,
                memory_cap_bytes,
            }) => {
                let cap = if memory_cap_bytes == 0 {
                    DEFAULT_MEMORY_CAP_BYTES
                } else {
                    memory_cap_bytes
                };
                let component = match cwasm_path {
                    Some(ref cwasm) => engine.load_or_compile_at(&wasm_path, cwasm),
                    None => engine.compile_file(&wasm_path),
                };
                let catalog = plugin_dir
                    .as_deref()
                    .and_then(|d| PluginCatalog::load_for_locale(d, &locale).ok())
                    .unwrap_or_default();
                let callbacks = Box::new(IpcCallbacks {
                    stdout: Arc::clone(&stdout),
                    service_rx: Arc::clone(&svc_rx),
                    next_call_id: Arc::clone(&next_call_id),
                    session: header.session,
                    run: header.run,
                    local_settings: parse_settings_map(&settings_json),
                    bidirectional,
                });
                match component {
                    Ok(comp) => match engine.instantiate(
                        &comp,
                        cap,
                        catalog,
                        PluginPermissions::default(),
                        callbacks,
                    ) {
                        Ok(mut inst) => {
                            match inst.init(
                                &plugin_id,
                                &version,
                                &locale,
                                to_wit_tier(tier),
                                if settings_json.is_empty() {
                                    "{}"
                                } else {
                                    &settings_json
                                },
                            ) {
                                Ok(commands) => {
                                    let subs: Vec<String> =
                                        inst.subscriptions().iter().cloned().collect();
                                    plugins.insert(plugin_id.clone(), inst);
                                    (
                                        Outcome::Ok,
                                        HostReply::ok(json!({
                                            "plugin_id": plugin_id,
                                            "commands": commands,
                                            "subscriptions": subs,
                                        })),
                                    )
                                }
                                Err(e) => host_error_reply(e),
                            }
                        }
                        Err(e) => host_error_reply(e),
                    },
                    Err(e) => host_error_reply(e),
                }
            }
            Ok(HostRequest::RunCommand {
                plugin_id,
                id,
                args_json,
                context_json,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match inst.run_command(
                    &id,
                    if args_json.is_empty() {
                        "{}"
                    } else {
                        &args_json
                    },
                    if context_json.is_empty() {
                        "{}"
                    } else {
                        &context_json
                    },
                ) {
                    Ok(out) => (
                        Outcome::Ok,
                        HostReply::ok(serde_json::from_str(&out).unwrap_or(Value::String(out))),
                    ),
                    Err(e) => host_error_reply(e),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::OnEvent {
                plugin_id,
                name,
                data_json,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match inst.on_event(&name, &data_json) {
                    Ok(()) => (Outcome::Ok, HostReply::ok(json!({}))),
                    Err(e) => host_error_reply(e),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::OnTimer {
                plugin_id,
                id,
                last,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match inst.on_timer(id, last) {
                    Ok(()) => (Outcome::Ok, HostReply::ok(json!({}))),
                    Err(e) => host_error_reply(e),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::ProvideCompletion {
                plugin_id,
                request_json,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match inst.provide_completion(&request_json) {
                    Ok(Some(out)) => (
                        Outcome::Ok,
                        HostReply::ok(serde_json::from_str(&out).unwrap_or(Value::String(out))),
                    ),
                    Ok(None) => (Outcome::Ok, HostReply::ok(Value::Null)),
                    Err(e) => host_error_reply(e),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::ProvideHover {
                plugin_id,
                request_json,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match inst.provide_hover(&request_json) {
                    Ok(Some(out)) => (
                        Outcome::Ok,
                        HostReply::ok(serde_json::from_str(&out).unwrap_or(Value::String(out))),
                    ),
                    Ok(None) => (Outcome::Ok, HostReply::ok(Value::Null)),
                    Err(e) => host_error_reply(e),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::ExportFormat {
                plugin_id,
                id,
                snapshot_json,
                options_json,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match inst.export_format(&id, &snapshot_json, &options_json) {
                    Ok(bytes) => (
                        Outcome::Ok,
                        HostReply::ok(json!({ "bytes_b64": hikari_base64::encode(&bytes) })),
                    ),
                    Err(e) => host_error_reply(e),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::ImportFormat {
                plugin_id,
                id,
                bytes_b64,
                filename,
            }) => match plugins.get_mut(&plugin_id) {
                Some(inst) => match hikari_base64::decode(bytes_b64.as_bytes()) {
                    Some(bytes) => match inst.import_format(&id, &bytes, &filename) {
                        Ok(out) => (
                            Outcome::Ok,
                            HostReply::ok(serde_json::from_str(&out).unwrap_or(Value::String(out))),
                        ),
                        Err(e) => host_error_reply(e),
                    },
                    None => (
                        Outcome::InvalidInput,
                        HostReply::err("invalid base64 in import_format"),
                    ),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply::err(format!("unknown plugin: {plugin_id}")),
                ),
            },
            Ok(HostRequest::MemoryStats) => {
                let mem = read_proc_memory_kb();
                (
                    Outcome::Ok,
                    HostReply::ok(json!({
                        "pss_kb": mem.pss_kb,
                        "rss_kb": mem.rss_kb,
                        "private_dirty_kb": mem.private_dirty_kb,
                        "vm_hwm_kb": mem.vm_hwm_kb,
                        "loaded_plugins": plugins.len(),
                    })),
                )
            }
            Err(e) => (
                Outcome::InvalidInput,
                HostReply::err(format!("bad request json: {e}")),
            ),
        };
        send_reply(&stdout, header, outcome, &reply)?;
    }

    drop(reader_thread);
    Ok(())
}

fn send_reply(
    stdout: &Arc<Mutex<Box<dyn Write + Send>>>,
    req_header: Header,
    outcome: Outcome,
    reply: &HostReply,
) -> Result<(), String> {
    let frame = encode_reply_frame(req_header, outcome, reply)
        .ok_or_else(|| "reply exceeds MAX_PAYLOAD".to_owned())?;
    let mut out = stdout.lock().unwrap();
    out.write_all(&frame).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_plugin_protocol::wire::encode_request_frame;
    use std::io::Cursor;

    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn server_handles_memory_stats_unknown_plugin_and_shutdown() {
        let mut input = Vec::new();
        input.extend(encode_request_frame(1, 1, 1, &HostRequest::MemoryStats).unwrap());
        input.extend(
            encode_request_frame(
                1,
                1,
                2,
                &HostRequest::RunCommand {
                    plugin_id: "missing.plugin".into(),
                    id: "greet".into(),
                    args_json: "{}".into(),
                    context_json: "{}".into(),
                },
            )
            .unwrap(),
        );
        input.extend(encode_request_frame(1, 1, 3, &HostRequest::Shutdown).unwrap());

        let out_buf = Arc::new(Mutex::new(Vec::new()));
        run_server(
            Box::new(Cursor::new(input)),
            Box::new(SharedWriter(Arc::clone(&out_buf))),
            false,
        )
        .unwrap();

        let bytes = out_buf.lock().unwrap();
        let mut decoder = Decoder::new();
        decoder.feed(&bytes);

        let f1 = decoder.take_frame().unwrap();
        assert_eq!(f1.header.request, 1);
        assert_eq!(f1.header.code, Outcome::Ok as u16);
        let r1: HostReply = serde_json::from_slice(decoder.payload(&f1)).unwrap();
        assert!(r1.ok);
        assert_eq!(r1.result.unwrap()["loaded_plugins"], 0);

        let f2 = decoder.take_frame().unwrap();
        assert_eq!(f2.header.request, 2);
        assert_eq!(f2.header.code, Outcome::InvalidInput as u16);
        let r2: HostReply = serde_json::from_slice(decoder.payload(&f2)).unwrap();
        assert!(!r2.ok);

        let f3 = decoder.take_frame().unwrap();
        assert_eq!(f3.header.request, 3);
        assert_eq!(f3.header.code, Outcome::Ok as u16);
    }
}
