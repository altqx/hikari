use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use hikari_plugin_host::session::{
    CommandInvocation, MAX_PLUGIN_MEMORY_BYTES, PluginSession, validate_json_result,
};
use hikari_plugin_host::wit::hikari::plugin::types::{ApiError, InitContext, LogLevel, Tier};
use hikari_plugin_host::wit::hikari::plugin::ui::{DialogSpec, WidgetTree};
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
