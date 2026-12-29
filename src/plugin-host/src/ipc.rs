use crate::callbacks::{AnswerCalls, ServiceCallbacks};
use crate::i18n::PluginCatalog;
use crate::wit::hikari::plugin::types::Tier;
use crate::{HostError, PluginInstance, PluginPermissions, SharedEngine};
use hikari_helper_framing::{Decoder, Header, Outcome, encode, kind};
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{
    HostReply, HostRequest, MAX_PLUGIN_MEMORY_BYTES, ServiceCall, ServiceReply, encode_reply_frame,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

pub(crate) fn to_wit_tier(tier: TrustTier) -> Tier {
    match tier {
        TrustTier::Restricted => Tier::Restricted,
        TrustTier::Unrestricted => Tier::Unrestricted,
    }
}

struct IpcCallbacks {
    stdout: Arc<Mutex<Box<dyn Write + Send>>>,
    service_rx: Arc<Mutex<mpsc::Receiver<(u64, ServiceReply)>>>,
    next_call_id: Arc<AtomicU64>,
    session: u64,
    run: u64,
}

impl IpcCallbacks {
    fn roundtrip(&self, call: &ServiceCall) -> Result<ServiceReply, String> {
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

impl AnswerCalls for IpcCallbacks {
    fn answer(&mut self, call: &ServiceCall) -> Result<String, PluginRpcError> {
        let reply = self
            .roundtrip(call)
            .map_err(|message| PluginRpcError::refused("ipc_error", message))?;
        match reply {
            ServiceReply { ok: true, .. } => {
                Ok(reply.payload_json.unwrap_or_else(|| "{}".to_owned()))
            }
            ServiceReply { error, .. } => Err(error
                .unwrap_or_else(|| PluginRpcError::refused("error", "the service call failed"))),
        }
    }
}

fn host_error_reply(err: HostError) -> (Outcome, HostReply) {
    match err {
        HostError::Stopped => (Outcome::Cancelled, HostReply::broken_off("stopped")),
        HostError::MemoryLimitExceeded(_) | HostError::Trapped(_) => {
            (Outcome::Failed, HostReply::broken_off(err.to_string()))
        }
        _ => (Outcome::Failed, HostReply::err(err.to_string())),
    }
}

fn on_plugin(
    plugins: &mut HashMap<String, PluginInstance>,
    plugin_id: &str,
    work: impl FnOnce(&mut PluginInstance) -> Result<Value, HostError>,
) -> (Outcome, HostReply) {
    let Some(inst) = plugins.get_mut(plugin_id) else {
        return (
            Outcome::InvalidInput,
            HostReply::err(format!("unknown plugin: {plugin_id}")),
        );
    };
    match work(inst) {
        Ok(result) => (Outcome::Ok, HostReply::ok(result)),
        Err(e) => host_error_reply(e),
    }
}

fn json_or_text(out: String) -> Value {
    serde_json::from_str(&out).unwrap_or(Value::String(out))
}

pub fn run_stdio_server() -> Result<(), String> {
    let stdin = Box::new(std::io::stdin());
    let stdout: Box<dyn Write + Send> = Box::new(std::io::stdout());
    run_server(stdin, stdout)
}

pub fn run_server(
    mut reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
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
        cancel_engine.increment_epoch();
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
                background,
            }) => {
                let cap = if memory_cap_bytes == 0 {
                    MAX_PLUGIN_MEMORY_BYTES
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
                let callbacks = ServiceCallbacks(Box::new(IpcCallbacks {
                    stdout: Arc::clone(&stdout),
                    service_rx: Arc::clone(&svc_rx),
                    next_call_id: Arc::clone(&next_call_id),
                    session: header.session,
                    run: header.run,
                }));
                match component {
                    Ok(comp) => match engine.instantiate(
                        &comp,
                        cap,
                        catalog,
                        PluginPermissions { background },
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
            }) => on_plugin(&mut plugins, &plugin_id, |inst| {
                inst.run_command(&id, &args_json, &context_json)
                    .map(json_or_text)
            }),
            Ok(HostRequest::OnEvent {
                plugin_id,
                name,
                data_json,
            }) => on_plugin(&mut plugins, &plugin_id, |inst| {
                inst.on_event(&name, &data_json).map(|()| json!({}))
            }),
            Ok(HostRequest::OnTimer {
                plugin_id,
                id,
                last,
            }) => on_plugin(&mut plugins, &plugin_id, |inst| {
                inst.on_timer(id, last).map(|()| json!({}))
            }),
            Ok(HostRequest::ProvideCompletion {
                plugin_id,
                request_json,
            }) => on_plugin(&mut plugins, &plugin_id, |inst| {
                inst.provide_completion(&request_json)
                    .map(|out| out.map_or(Value::Null, json_or_text))
            }),
            Ok(HostRequest::ProvideHover {
                plugin_id,
                request_json,
            }) => on_plugin(&mut plugins, &plugin_id, |inst| {
                inst.provide_hover(&request_json)
                    .map(|out| out.map_or(Value::Null, json_or_text))
            }),
            Ok(HostRequest::ExportFormat {
                plugin_id,
                id,
                snapshot_json,
                options_json,
            }) => on_plugin(&mut plugins, &plugin_id, |inst| {
                inst.export_format(&id, &snapshot_json, &options_json)
                    .map(|bytes| json!({ "bytes_b64": hikari_base64::encode(&bytes) }))
            }),
            Ok(HostRequest::ImportFormat {
                plugin_id,
                id,
                bytes_b64,
                filename,
            }) => match hikari_base64::decode(bytes_b64.as_bytes()) {
                Some(bytes) => on_plugin(&mut plugins, &plugin_id, |inst| {
                    inst.import_format(&id, &bytes, &filename).map(json_or_text)
                }),
                None => (
                    Outcome::InvalidInput,
                    HostReply::err("invalid base64 in import_format"),
                ),
            },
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
    fn server_handles_unknown_plugin_and_shutdown() {
        let mut input = Vec::new();
        input.extend(
            encode_request_frame(
                1,
                1,
                1,
                &HostRequest::RunCommand {
                    plugin_id: "missing.plugin".into(),
                    id: "greet".into(),
                    args_json: "{}".into(),
                    context_json: "{}".into(),
                },
            )
            .unwrap(),
        );
        input.extend(encode_request_frame(1, 1, 2, &HostRequest::Shutdown).unwrap());

        let out_buf = Arc::new(Mutex::new(Vec::new()));
        run_server(
            Box::new(Cursor::new(input)),
            Box::new(SharedWriter(Arc::clone(&out_buf))),
        )
        .unwrap();

        let bytes = out_buf.lock().unwrap();
        let mut decoder = Decoder::new();
        decoder.feed(&bytes);

        let f1 = decoder.take_frame().unwrap();
        assert_eq!(f1.header.request, 1);
        assert_eq!(f1.header.code, Outcome::InvalidInput as u16);
        let r1: HostReply = serde_json::from_slice(decoder.payload(&f1)).unwrap();
        assert!(!r1.ok);

        let f2 = decoder.take_frame().unwrap();
        assert_eq!(f2.header.request, 2);
        assert_eq!(f2.header.code, Outcome::Ok as u16);
    }

    #[test]
    fn a_refused_setting_keeps_the_value_the_app_has() {
        let refused = PluginRpcError::refused("not_found", "no such setting");
        let (replies, service_rx) = mpsc::channel();
        replies.send((1, ServiceReply::refused(refused))).unwrap();
        replies.send((2, ServiceReply::value(&json!(3)))).unwrap();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut callbacks = ServiceCallbacks(Box::new(IpcCallbacks {
            stdout: Arc::new(Mutex::new(Box::new(SharedWriter(Arc::clone(&sent))))),
            service_rx: Arc::new(Mutex::new(service_rx)),
            next_call_id: Arc::new(AtomicU64::new(1)),
            session: 1,
            run: 1,
        }));
        assert_eq!(
            callbacks.setting_set("size", "9"),
            Err("no such setting".to_owned())
        );
        assert_eq!(callbacks.setting_get("size"), Some("3".to_owned()));
    }
}
