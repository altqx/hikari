use crate::i18n::Catalog;
use crate::wit::hikari::plugin::types::Tier;
use crate::{DEFAULT_MEMORY_CAP_BYTES, NoopCallbacks, PluginInstance, SharedEngine, read_proc_memory_kb};
use hikari_helper_framing::{Decoder, Header, Outcome, encode, kind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HostRequest {
    Load {
        plugin_id: String,
        wasm_path: PathBuf,
        cwasm_path: Option<PathBuf>,
        plugin_dir: Option<PathBuf>,
        locale: Option<String>,
        memory_cap_bytes: Option<usize>,
    },
    RunCommand {
        plugin_id: String,
        id: String,
        #[serde(default)]
        args_json: String,
        #[serde(default)]
        context_json: String,
    },
    MemoryStats,
    Shutdown,
}

#[derive(Serialize)]
pub struct HostReply {
    pub ok: bool,
    pub result: Option<Value>,
    pub error: Option<String>,
}

/// Runs a framed stdin/stdout IPC server supporting one or many loaded plugin instances
/// and out-of-band `CANCEL` frames that increment the wasmtime epoch immediately.
pub fn serve_stdio() -> Result<(), String> {
    let engine = SharedEngine::new().map_err(|e| e.to_string())?;
    let cancel_engine = engine.clone();
    let (tx, rx) = mpsc::channel::<(Header, Vec<u8>)>();

    let reader_thread = thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut decoder = Decoder::new();
        let mut buf = [0u8; 8192];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    decoder.feed(&buf[..n]);
                    while let Some(frame) = decoder.take_frame() {
                        let header = frame.header;
                        let payload = decoder.payload(&frame).to_vec();
                        if header.kind == kind::CANCEL {
                            cancel_engine.increment_epoch();
                            continue;
                        }
                        if tx.send((header, payload)).is_err() {
                            return;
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
    let mut stdout = std::io::stdout().lock();

    for (header, payload) in rx {
        let reply = match serde_json::from_slice::<HostRequest>(&payload) {
            Ok(HostRequest::Shutdown) => {
                send_reply(&mut stdout, header, Outcome::Ok, &HostReply {
                    ok: true,
                    result: Some(Value::Null),
                    error: None,
                })?;
                break;
            }
            Ok(HostRequest::Load {
                plugin_id,
                wasm_path,
                cwasm_path,
                plugin_dir,
                locale,
                memory_cap_bytes,
            }) => {
                let comp = if let Some(cwasm) = cwasm_path.as_deref()
                    && cwasm.exists()
                {
                    engine.load_cwasm(cwasm)
                } else {
                    engine.compile_file(&wasm_path)
                };
                match comp {
                    Ok(component) => {
                        let catalog = plugin_dir
                            .as_deref()
                            .map(|d| Catalog::load_plugin_locale(d, locale.as_deref().unwrap_or("en")))
                            .unwrap_or_default();
                        match engine.instantiate(
                            &component,
                            memory_cap_bytes.unwrap_or(DEFAULT_MEMORY_CAP_BYTES),
                            catalog,
                            Box::new(NoopCallbacks),
                        ) {
                            Ok(mut instance) => {
                                match instance.init(&plugin_id, "1.0.0", locale.as_deref().unwrap_or("en"), Tier::Restricted, "{}") {
                                    Ok(cmds) => {
                                        plugins.insert(plugin_id, instance);
                                        (
                                            Outcome::Ok,
                                            HostReply {
                                                ok: true,
                                                result: Some(serde_json::json!({ "commands": cmds })),
                                                error: None,
                                            },
                                        )
                                    }
                                    Err(e) => (
                                        Outcome::Failed,
                                        HostReply {
                                            ok: false,
                                            result: None,
                                            error: Some(e.to_string()),
                                        },
                                    ),
                                }
                            }
                            Err(e) => (
                                Outcome::Failed,
                                HostReply {
                                    ok: false,
                                    result: None,
                                    error: Some(e.to_string()),
                                },
                            ),
                        }
                    }
                    Err(e) => (
                        Outcome::Failed,
                        HostReply {
                            ok: false,
                            result: None,
                            error: Some(e.to_string()),
                        },
                    ),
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
                    if args_json.is_empty() { "{}" } else { &args_json },
                    if context_json.is_empty() { "{}" } else { &context_json },
                ) {
                    Ok(out) => (
                        Outcome::Ok,
                        HostReply {
                            ok: true,
                            result: serde_json::from_str(&out).ok().or(Some(Value::String(out))),
                            error: None,
                        },
                    ),
                    Err(crate::HostError::Stopped) => (
                        Outcome::Cancelled,
                        HostReply {
                            ok: false,
                            result: None,
                            error: Some("stopped".into()),
                        },
                    ),
                    Err(e) => (
                        Outcome::Failed,
                        HostReply {
                            ok: false,
                            result: None,
                            error: Some(e.to_string()),
                        },
                    ),
                },
                None => (
                    Outcome::InvalidInput,
                    HostReply {
                        ok: false,
                        result: None,
                        error: Some(format!("unknown plugin: {plugin_id}")),
                    },
                ),
            },
            Ok(HostRequest::MemoryStats) => {
                let mem = read_proc_memory_kb();
                (
                    Outcome::Ok,
                    HostReply {
                        ok: true,
                        result: Some(serde_json::json!({
                            "pss_kb": mem.pss_kb,
                            "rss_kb": mem.rss_kb,
                            "private_dirty_kb": mem.private_dirty_kb,
                            "vm_hwm_kb": mem.vm_hwm_kb,
                            "loaded_plugins": plugins.len(),
                        })),
                        error: None,
                    },
                )
            }
            Err(e) => (
                Outcome::InvalidInput,
                HostReply {
                    ok: false,
                    result: None,
                    error: Some(format!("bad request json: {e}")),
                },
            ),
        };
        send_reply(&mut stdout, header, reply.0, &reply.1)?;
    }

    drop(reader_thread);
    Ok(())
}

fn send_reply(
    stdout: &mut dyn Write,
    req_header: Header,
    outcome: Outcome,
    reply: &HostReply,
) -> Result<(), String> {
    let payload = serde_json::to_vec(reply).map_err(|e| e.to_string())?;
    let header = Header {
        kind: kind::TERMINAL,
        code: outcome as u16,
        session: req_header.session,
        run: req_header.run,
        request: req_header.request,
    };
    let frame = encode(&header, &payload).ok_or_else(|| "reply exceeds MAX_PAYLOAD".to_owned())?;
    stdout.write_all(&frame).map_err(|e| e.to_string())?;
    stdout.flush().map_err(|e| e.to_string())
}
