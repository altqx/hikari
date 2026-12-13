use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use hikari_plugin_host::session::{
    CommandInvocation, MAX_PLUGIN_MEMORY_BYTES, PluginSession, ScriptError, validate_json_result,
};
use hikari_plugin_host::wit::hikari::plugin::types::{ApiError, InitContext, LogLevel, Tier};
use hikari_plugin_host::wit::hikari::plugin::ui::{
    DialogButton, DialogSpec, LabelWidget, WidgetKind, WidgetNode, WidgetTree,
};
use hikari_plugin_host::{DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, HostError, PluginPermissions};
use serde_json::{Value, json};

type ApiAnswerFn = Box<dyn FnMut(&str, &Value) -> Result<Value, ApiError> + Send>;

#[derive(Default)]
struct MockHost {
    settings: Arc<Mutex<BTreeMap<String, String>>>,
    api_calls: Arc<Mutex<Vec<(String, Value)>>>,
    subscribes: Arc<Mutex<Vec<String>>>,
    notifications: Arc<Mutex<Vec<(LogLevel, bool, String)>>>,
    panel_renders: Arc<Mutex<Vec<String>>>,
    dialog_shows: Arc<Mutex<Vec<String>>>,
    files_calls: Arc<Mutex<Vec<(String, Value)>>>,
    net_calls: Arc<Mutex<Vec<(String, Value)>>>,
    api_fn: Option<ApiAnswerFn>,
    dialog_ask_answer: Option<String>,
    refuse_panel_render: Option<String>,
}

impl HostCallbacks for MockHost {
    fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        self.api_calls
            .lock()
            .unwrap()
            .push((operation.to_owned(), params.clone()));
        if let Some(ref mut f) = self.api_fn {
            return f(operation, &params).map(|v| v.to_string());
        }
        Ok(json!({ "ok": true }).to_string())
    }

    fn notify(&mut self, level: LogLevel, toast: bool, text: &str) {
        self.notifications
            .lock()
            .unwrap()
            .push((level, toast, text.to_owned()));
    }

    fn setting_get(&mut self, id: &str) -> Option<String> {
        self.settings.lock().unwrap().get(id).cloned()
    }

    fn setting_set(&mut self, id: &str, value_json: &str) -> Result<(), String> {
        self.settings
            .lock()
            .unwrap()
            .insert(id.to_owned(), value_json.to_owned());
        Ok(())
    }

    fn subscribe(&mut self, event: &str) -> Result<(), String> {
        self.subscribes.lock().unwrap().push(event.to_owned());
        Ok(())
    }

    fn panel_render(&mut self, panel_id: &str, _tree: &WidgetTree) -> Result<(), String> {
        if let Some(ref msg) = self.refuse_panel_render {
            return Err(msg.clone());
        }
        self.panel_renders.lock().unwrap().push(panel_id.to_owned());
        Ok(())
    }

    fn dialog_show(&mut self, dialog_id: &str, _spec: &DialogSpec) -> Result<(), String> {
        self.dialog_shows.lock().unwrap().push(dialog_id.to_owned());
        Ok(())
    }

    fn dialog_ask(&mut self, _dialog_id: &str, _spec: &DialogSpec) -> Result<String, String> {
        self.dialog_ask_answer
            .clone()
            .ok_or_else(|| "no answer".to_owned())
    }

    fn files_call(&mut self, operation: &str, params_json: &str) -> Result<String, String> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        self.files_calls
            .lock()
            .unwrap()
            .push((operation.to_owned(), params));
        Ok(json!({ "ok": true }).to_string())
    }

    fn net_call(&mut self, operation: &str, params_json: &str) -> Result<String, String> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        self.net_calls
            .lock()
            .unwrap()
            .push((operation.to_owned(), params));
        Ok(json!({ "status": 200 }).to_string())
    }
}

fn init_ctx(id: &str, tier: Tier) -> InitContext {
    InitContext {
        plugin_id: id.to_owned(),
        version: "2.1.0".to_owned(),
        locale: "en".to_owned(),
        tier,
        settings_json: "{}".to_owned(),
    }
}

fn perms(cmds: &[&str]) -> PluginPermissions {
    PluginPermissions {
        background: false,
        declared_commands: cmds.iter().map(|s| (*s).to_owned()).collect(),
        declared_formats: HashSet::new(),
    }
}

fn sample_tree() -> WidgetTree {
    WidgetTree {
        nodes: vec![WidgetNode {
            id: Some("title".to_owned()),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind: WidgetKind::Label(LabelWidget {
                text: "Hello".to_owned(),
                style: None,
                wrap: false,
            }),
        }],
        root: 0,
        menu: vec![],
        drop: false,
    }
}

fn sample_dialog() -> DialogSpec {
    DialogSpec {
        title: "Confirm".to_owned(),
        body: sample_tree(),
        buttons: vec![DialogButton {
            id: "ok".to_owned(),
            text: "OK".to_owned(),
            style: Some("primary".to_owned()),
        }],
        width: None,
        height: None,
    }
}

// parity: PluginStateTest.ARestrictedPluginReachesNoUnsafeLibrary
#[test]
fn a_restricted_plugin_reaches_no_unsafe_library() {
    let session = PluginSession::new(
        init_ctx("org.example.safe", Tier::Restricted),
        perms(&[]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    assert_eq!(session.tier(), Tier::Restricted);
    assert!(!session.permissions.background);
    let mut noop = hikari_plugin_host::NoopCallbacks;
    assert!(noop.files_call("read", "{}").is_err());
    assert!(noop.net_call("get", "{}").is_err());
}

// parity: PluginStateTest.TheMemoryLimitStopsAGreedyPlugin
#[test]
fn the_memory_limit_stops_a_greedy_plugin() {
    let mut session = PluginSession::new(
        init_ctx("org.example.greedy", Tier::Restricted),
        perms(&[]),
        4 * 1024 * 1024,
    );
    assert!(session.try_alloc_memory(2 * 1024 * 1024).is_ok());
    let err = session.try_alloc_memory(8 * 1024 * 1024).unwrap_err();
    assert!(matches!(err, HostError::MemoryLimitExceeded(_)));
}

// parity: PluginStateTest.APluginMayHoldTwoGigabytes
#[test]
fn a_plugin_may_hold_two_gigabytes() {
    let mut session = PluginSession::new(
        init_ctx("org.example.big", Tier::Restricted),
        perms(&[]),
        MAX_PLUGIN_MEMORY_BYTES,
    );
    assert!(session.try_alloc_memory(MAX_PLUGIN_MEMORY_BYTES).is_ok());
    assert_eq!(session.peak_memory_bytes, MAX_PLUGIN_MEMORY_BYTES);
    assert!(
        session
            .try_alloc_memory(MAX_PLUGIN_MEMORY_BYTES + 1)
            .is_err()
    );
}

// parity: PluginStateTest.AMemoryErrorInACommandLeavesThePluginUsable
#[test]
fn a_memory_error_in_a_command_leaves_the_plugin_usable() {
    let mut session = PluginSession::new(
        init_ctx("org.example.oom", Tier::Restricted),
        perms(&["oom", "ok"]),
        4 * 1024 * 1024,
    );
    assert!(session.try_alloc_memory(16 * 1024 * 1024).is_err());
    session
        .register_command("ok", Box::new(|_, _| Ok(json!({ "usable": true }))))
        .unwrap();
    let mut host = MockHost::default();
    let res = session
        .run_command(
            "ok",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(res["usable"], true);
}

// parity: PluginStateTest.CommandsRunTheirRegisteredHandlers
#[test]
fn commands_run_their_registered_handlers() {
    let mut session = PluginSession::new(
        init_ctx("org.example.cmd", Tier::Restricted),
        perms(&["run"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    let ran = Arc::new(Mutex::new(false));
    let ran_clone = Arc::clone(&ran);
    session
        .register_command(
            "run",
            Box::new(move |_, _| {
                *ran_clone.lock().unwrap() = true;
                Ok(json!({ "ran": true }))
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    session
        .run_command(
            "run",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert!(*ran.lock().unwrap());
}

// parity: PluginStateTest.AHandlerGetsItsArgsAndHowItWasRun
#[test]
fn a_handler_gets_its_args_and_how_it_was_run() {
    let mut session = PluginSession::new(
        init_ctx("org.example.args", Tier::Restricted),
        perms(&["shift"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "shift",
            Box::new(|_, inv| Ok(json!({ "ms": inv.args["ms"], "via": inv.via }))),
        )
        .unwrap();
    let mut host = MockHost::default();
    let res = session
        .run_command(
            "shift",
            &CommandInvocation {
                args: json!({ "ms": 250 }),
                via: "shortcut".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(res["ms"], 250);
    assert_eq!(res["via"], "shortcut");
}

// parity: PluginStateTest.WhatAHandlerReturnsIsTheCommandsResult
#[test]
fn what_a_handler_returns_is_the_commands_result() {
    let mut session = PluginSession::new(
        init_ctx("org.example.res", Tier::Restricted),
        perms(&["compute"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "compute",
            Box::new(|_, _| Ok(json!({ "items": [1, 2, 3], "ok": true }))),
        )
        .unwrap();
    let mut host = MockHost::default();
    let res = session
        .run_command(
            "compute",
            &CommandInvocation {
                args: json!({}),
                via: "api".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(res, json!({ "items": [1, 2, 3], "ok": true }));
}

// parity: PluginStateTest.AResultThatIsNotJsonFailsTheCommand
#[test]
fn a_result_that_is_not_json_fails_the_command() {
    assert!(validate_json_result(r#"{"ok":true}"#).is_ok());
    let err = validate_json_result("NaN").unwrap_err();
    assert!(err.message.contains("not valid JSON"));
}

// parity: PluginStateTest.OnlyDeclaredCommandsTakeHandlersAndOnlyOnce
#[test]
fn only_declared_commands_take_handlers_and_only_once() {
    let mut session = PluginSession::new(
        init_ctx("org.example.decl", Tier::Restricted),
        perms(&["declared"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    assert!(
        session
            .register_command("declared", Box::new(|_, _| Ok(Value::Null)))
            .is_ok()
    );
    assert!(
        session
            .register_command("declared", Box::new(|_, _| Ok(Value::Null)))
            .is_err()
    );
    assert!(
        session
            .register_command("undeclared", Box::new(|_, _| Ok(Value::Null)))
            .is_err()
    );
}

// parity: PluginStateTest.AnErrorCarriesItsPlaceAndTraceback
#[test]
fn an_error_carries_its_place_and_traceback() {
    let mut session = PluginSession::new(
        init_ctx("org.example.tb", Tier::Restricted),
        perms(&["fail"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "fail",
            Box::new(|_, _| {
                Err(ScriptError {
                    message: "bad input".to_owned(),
                    place: "src/lib.rs:88".to_owned(),
                    traceback: vec![
                        "inner (src/lib.rs:88)".to_owned(),
                        "fail (src/lib.rs:14)".to_owned(),
                    ],
                })
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let err = session
        .run_command(
            "fail",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap_err();
    assert_eq!(err.place, "src/lib.rs:88");
    assert_eq!(err.traceback.len(), 2);
}

// parity: PluginStateTest.SettingsReadAndWriteThroughHikariSub
#[test]
fn settings_read_and_write_through_hikarisub() {
    let mut session = PluginSession::new(
        init_ctx("org.example.set", Tier::Restricted),
        perms(&["rw"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "rw",
            Box::new(|ctx, _| {
                ctx.set_setting("threshold", json!(42)).unwrap();
                Ok(ctx.get_setting("threshold").unwrap_or(Value::Null))
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let settings = Arc::clone(&host.settings);
    let out = session
        .run_command(
            "rw",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out, json!(42));
    assert_eq!(
        settings
            .lock()
            .unwrap()
            .get("threshold")
            .map(String::as_str),
        Some("42")
    );
}

// parity: PluginStateTest.ASettingChangedInThePluginManagerReadsAtOnce
#[test]
fn a_setting_changed_in_the_plugin_manager_reads_at_once() {
    let mut session = PluginSession::new(
        init_ctx("org.example.live", Tier::Restricted),
        perms(&["read"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session.update_setting_from_manager("mode", json!("strict"));
    session
        .register_command(
            "read",
            Box::new(|ctx, _| Ok(ctx.get_setting("mode").unwrap_or(Value::Null))),
        )
        .unwrap();
    let mut host = MockHost::default();
    let out = session
        .run_command(
            "read",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out, json!("strict"));
}

// parity: PluginStateTest.CallsReachTheHikariApiAsJson
#[test]
fn calls_reach_the_hikari_api_as_json() {
    let mut session = PluginSession::new(
        init_ctx("org.example.api", Tier::Restricted),
        perms(&["go"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "go",
            Box::new(|ctx, _| {
                let r = ctx
                    .api_call("styles.list", json!({ "include_unused": true }))
                    .unwrap();
                Ok(r)
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let calls = Arc::clone(&host.api_calls);
    session
        .run_command(
            "go",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded[0].0, "styles.list");
    assert_eq!(recorded[0].1, json!({ "include_unused": true }));
}

// parity: PluginStateTest.EventsSubscribeOnceAndEveryHandlerRuns
#[test]
fn events_subscribe_once_and_every_handler_runs() {
    let mut session = PluginSession::new(
        init_ctx("org.example.ev", Tier::Restricted),
        perms(&[]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    let mut host = MockHost::default();
    let subs = Arc::clone(&host.subscribes);
    let hits = Arc::new(Mutex::new(Vec::new()));
    let h1 = Arc::clone(&hits);
    let h2 = Arc::clone(&hits);

    session
        .on_event(
            "document.changed",
            &mut host,
            Box::new(move |_, v| h1.lock().unwrap().push(format!("a:{}", v["rev"]))),
        )
        .unwrap();
    session
        .on_event(
            "document.changed",
            &mut host,
            Box::new(move |_, v| h2.lock().unwrap().push(format!("b:{}", v["rev"]))),
        )
        .unwrap();
    assert_eq!(subs.lock().unwrap().len(), 1);

    session.dispatch_event("document.changed", &json!({ "rev": 7 }), &mut host);
    assert_eq!(*hits.lock().unwrap(), vec!["a:7", "b:7"]);
}

// parity: PluginStateTest.PrintGoesToTheLogWithoutAToast
#[test]
fn print_goes_to_the_log_without_a_toast() {
    let mut session = PluginSession::new(
        init_ctx("org.example.log", Tier::Restricted),
        perms(&["say"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "say",
            Box::new(|ctx, _| {
                ctx.print_log("hello log");
                Ok(Value::Null)
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let notes = Arc::clone(&host.notifications);
    session
        .run_command(
            "say",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    let n = notes.lock().unwrap();
    assert_eq!(n.len(), 1);
    assert!(!n[0].1);
    assert_eq!(n[0].2, "hello log");
}

// parity: PluginStateTest.TheHikariGlobalNamesThePlugin
#[test]
fn the_hikari_global_names_the_plugin() {
    let session = PluginSession::new(
        init_ctx("org.example.named", Tier::Restricted),
        perms(&[]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    assert_eq!(session.init.plugin_id, "org.example.named");
    assert_eq!(session.init.version, "2.1.0");
    assert_eq!(session.init.locale, "en");
}

// parity: PluginStateTest.ADocumentReadPagesItsLinesAtOneRevision
#[test]
fn a_document_read_pages_its_lines_at_one_revision() {
    let mut session = PluginSession::new(
        init_ctx("org.example.read", Tier::Restricted),
        perms(&["read_all"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "read_all",
            Box::new(|ctx, _| {
                let (rev, lines) = ctx.read_document_paged(2).unwrap();
                Ok(json!({ "revision": rev, "count": lines.len() }))
            }),
        )
        .unwrap();
    let mut host = MockHost {
        api_fn: Some(Box::new(|_, params| {
            let offset = params["offset"].as_u64().unwrap_or(0);
            match offset {
                0 => Ok(json!({ "revision": 5, "lines": [{"id":1},{"id":2}], "has_more": true })),
                2 => Ok(json!({ "revision": 5, "lines": [{"id":3}], "has_more": false })),
                _ => Ok(json!({ "revision": 5, "lines": [], "has_more": false })),
            }
        })),
        ..Default::default()
    };
    let out = session
        .run_command(
            "read_all",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out["revision"], 5);
    assert_eq!(out["count"], 3);
}

// parity: PluginStateTest.AReadStartsAgainWhenTheDocumentMovesAndGivesUpAsBusy
#[test]
fn a_read_starts_again_when_the_document_moves_and_gives_up_as_busy() {
    let mut session = PluginSession::new(
        init_ctx("org.example.drift", Tier::Restricted),
        perms(&["read_all"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "read_all",
            Box::new(|ctx, _| match ctx.read_document_paged(1) {
                Ok((rev, lines)) => Ok(json!({ "revision": rev, "count": lines.len() })),
                Err(e) => Err(ScriptError {
                    message: e.code,
                    place: "read".to_owned(),
                    traceback: vec![],
                }),
            }),
        )
        .unwrap();

    let mut tick = 0u64;
    let mut host_recover = MockHost {
        api_fn: Some(Box::new(move |_, params| {
            tick += 1;
            let offset = params["offset"].as_u64().unwrap_or(0);
            if tick == 2 {
                return Ok(json!({ "revision": 2, "lines": [{"id":2}], "has_more": false }));
            }
            let rev = if tick == 1 { 1 } else { 2 };
            Ok(json!({ "revision": rev, "lines": [{"id": offset + 1}], "has_more": offset == 0 }))
        })),
        ..Default::default()
    };
    let ok = session
        .run_command(
            "read_all",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host_recover,
        )
        .unwrap();
    assert_eq!(ok["revision"], 2);
    assert_eq!(ok["count"], 2);

    let mut rev_counter = 0u64;
    let mut host_busy = MockHost {
        api_fn: Some(Box::new(move |_, _| {
            rev_counter += 1;
            Ok(json!({ "revision": rev_counter, "lines": [{"id":1}], "has_more": true }))
        })),
        ..Default::default()
    };
    let err = session
        .run_command(
            "read_all",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host_busy,
        )
        .unwrap_err();
    assert_eq!(err.message, "busy");
}

// parity: PluginStateTest.AnEditStagesEveryChangeIntoOneApplyUnderTheLock
#[test]
fn an_edit_stages_every_change_into_one_apply_under_the_lock() {
    let mut session = PluginSession::new(
        init_ctx("org.example.edit", Tier::Restricted),
        perms(&["edit"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "edit",
            Box::new(|ctx, _| {
                let res = ctx
                    .run_edit(3, |ops| {
                        ops.push(json!({ "op": "set_text", "id": 1, "text": "A" }));
                        ops.push(json!({ "op": "set_text", "id": 2, "text": "B" }));
                        Ok(())
                    })
                    .unwrap();
                Ok(res.unwrap_or(Value::Null))
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let calls = Arc::clone(&host.api_calls);
    session
        .run_command(
            "edit",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, "lines.apply");
    assert_eq!(recorded[0].1["operations"].as_array().unwrap().len(), 2);
}

// parity: PluginStateTest.AnEditWithNothingStagedAppliesNothing
#[test]
fn an_edit_with_nothing_staged_applies_nothing() {
    let mut session = PluginSession::new(
        init_ctx("org.example.noop_edit", Tier::Restricted),
        perms(&["edit"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "edit",
            Box::new(|ctx, _| {
                let res = ctx.run_edit(3, |_ops| Ok(())).unwrap();
                Ok(json!({ "applied": res.is_some() }))
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let calls = Arc::clone(&host.api_calls);
    let out = session
        .run_command(
            "edit",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out["applied"], false);
    assert!(calls.lock().unwrap().is_empty());
}

// parity: PluginStateTest.AStaleOrBusyEditReturnsTheError
#[test]
fn a_stale_or_busy_edit_returns_the_error() {
    let mut session = PluginSession::new(
        init_ctx("org.example.stale", Tier::Restricted),
        perms(&["edit"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "edit",
            Box::new(|ctx, _| {
                match ctx.run_edit(1, |ops| {
                    ops.push(json!({ "op": "set_text", "id": 1, "text": "X" }));
                    Ok(())
                }) {
                    Ok(_) => Ok(json!({})),
                    Err(e) => Err(ScriptError {
                        message: e.code,
                        place: "edit".to_owned(),
                        traceback: vec![],
                    }),
                }
            }),
        )
        .unwrap();
    let mut host = MockHost {
        api_fn: Some(Box::new(|_, _| {
            Err(ApiError {
                code: "stale".to_owned(),
                message: "revision mismatch".to_owned(),
                data_json: None,
            })
        })),
        ..Default::default()
    };
    let err = session
        .run_command(
            "edit",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap_err();
    assert_eq!(err.message, "stale");
}

// parity: PluginStateTest.SelectionsGoThroughTheApi
#[test]
fn selections_go_through_the_api() {
    let mut session = PluginSession::new(
        init_ctx("org.example.sel", Tier::Restricted),
        perms(&["select"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "select",
            Box::new(|ctx, _| {
                ctx.api_call("selection.set", json!({ "ids": [2, 5], "active": 2 }))
                    .unwrap();
                ctx.api_call("selection.get", json!({}))
                    .map_err(|e| ScriptError {
                        message: e.message,
                        place: "sel".to_owned(),
                        traceback: vec![],
                    })
            }),
        )
        .unwrap();
    let mut host = MockHost {
        api_fn: Some(Box::new(|op, _| match op {
            "selection.get" => Ok(json!({ "ids": [2, 5], "active": 2 })),
            _ => Ok(json!({})),
        })),
        ..Default::default()
    };
    let out = session
        .run_command(
            "select",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out["ids"], json!([2, 5]));
}

// parity: PluginStateTest.PanelsAndDialogsGoToHikariSubAsTheirOwnService
#[test]
fn panels_and_dialogs_go_to_hikarisub_as_their_own_service() {
    let mut session = PluginSession::new(
        init_ctx("org.example.ui", Tier::Restricted),
        perms(&["show"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "show",
            Box::new(|ctx, _| {
                ctx.panel_render("main", &sample_tree(), "show:1")?;
                ctx.callbacks
                    .dialog_show("dlg", &sample_dialog())
                    .map_err(|m| ScriptError {
                        message: m,
                        place: "show:2".to_owned(),
                        traceback: vec![],
                    })?;
                Ok(json!({ "shown": true }))
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let panels = Arc::clone(&host.panel_renders);
    let dialogs = Arc::clone(&host.dialog_shows);
    session
        .run_command(
            "show",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(*panels.lock().unwrap(), vec!["main"]);
    assert_eq!(*dialogs.lock().unwrap(), vec!["dlg"]);
}

// parity: PluginStateTest.FilesAndNetworkGoToHikariSubAsTheirOwnServices
#[test]
fn files_and_network_go_to_hikarisub_as_their_own_services() {
    let mut session = PluginSession::new(
        init_ctx("org.example.io", Tier::Restricted),
        perms(&["fetch"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "fetch",
            Box::new(|ctx, _| {
                let f = ctx
                    .files_call("read", json!({ "path": "notes.txt" }))
                    .unwrap();
                let n = ctx
                    .net_call("get", json!({ "url": "https://api.example.com/v1" }))
                    .unwrap();
                Ok(json!({ "file": f, "net": n }))
            }),
        )
        .unwrap();
    let mut host = MockHost::default();
    let files = Arc::clone(&host.files_calls);
    let net = Arc::clone(&host.net_calls);
    let out = session
        .run_command(
            "fetch",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out["net"]["status"], 200);
    assert_eq!(files.lock().unwrap()[0].0, "read");
    assert_eq!(net.lock().unwrap()[0].0, "get");
}

// parity: PluginStateTest.AskReturnsTheButtonAndTheValues
#[test]
fn ask_returns_the_button_and_the_values() {
    let mut session = PluginSession::new(
        init_ctx("org.example.ask", Tier::Restricted),
        perms(&["ask"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "ask",
            Box::new(|ctx, _| ctx.dialog_ask("confirm", &sample_dialog())),
        )
        .unwrap();
    let mut host = MockHost {
        dialog_ask_answer: Some(
            json!({ "button": "ok", "values": { "name": "Hana" } }).to_string(),
        ),
        ..Default::default()
    };
    let out = session
        .run_command(
            "ask",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap();
    assert_eq!(out["button"], "ok");
    assert_eq!(out["values"]["name"], "Hana");
}

// parity: PluginStateTest.ARefusedRenderRaisesAtTheCallersLine
#[test]
fn a_refused_render_raises_at_the_callers_line() {
    let mut session = PluginSession::new(
        init_ctx("org.example.refuse", Tier::Restricted),
        perms(&["draw"]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "draw",
            Box::new(|ctx, _| {
                ctx.panel_render("main", &sample_tree(), "plugin.rs:77")?;
                Ok(Value::Null)
            }),
        )
        .unwrap();
    let mut host = MockHost {
        refuse_panel_render: Some("unknown widget kind".to_owned()),
        ..Default::default()
    };
    let err = session
        .run_command(
            "draw",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut host,
        )
        .unwrap_err();
    assert_eq!(err.place, "plugin.rs:77");
    assert!(err.message.contains("unknown widget kind"));
}

// parity: PluginStateTest.PanelAndDialogHandlersRunWithoutAnApiSubscription
#[test]
fn panel_and_dialog_handlers_run_without_an_api_subscription() {
    let mut session = PluginSession::new(
        init_ctx("org.example.handlers", Tier::Restricted),
        perms(&[]),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    let log = Arc::new(Mutex::new(Vec::new()));
    let l1 = Arc::clone(&log);
    let l2 = Arc::clone(&log);
    session.on_panel(
        "main",
        Box::new(move |_, v| {
            l1.lock()
                .unwrap()
                .push(format!("panel:{}", v["id"].as_str().unwrap_or("")));
        }),
    );
    session.on_dialog(
        "dlg",
        Box::new(move |_, v| {
            l2.lock()
                .unwrap()
                .push(format!("dialog:{}", v["button"].as_str().unwrap_or("")));
        }),
    );
    let mut host = MockHost::default();
    let subs = Arc::clone(&host.subscribes);
    session.dispatch_panel("main", &json!({ "id": "go" }), &mut host);
    session.dispatch_dialog("dlg", &json!({ "button": "ok" }), &mut host);

    assert!(subs.lock().unwrap().is_empty());
    assert_eq!(*log.lock().unwrap(), vec!["panel:go", "dialog:ok"]);
}
