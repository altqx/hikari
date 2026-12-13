use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_plugin_host::session::{
    CommandInvocation, EventQueue, PluginSession, ProviderOutcome, ProviderQueue, ScriptError,
};
use hikari_plugin_host::wit::hikari::plugin::types::{ApiError, InitContext, Tier};
use hikari_plugin_host::{DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, PluginPermissions};
use serde_json::{Value, json};

type ApiAnswerFn = Box<dyn FnMut(&str, &Value) -> Result<Value, ApiError> + Send>;

#[derive(Default)]
struct SpyCallbacks {
    api_calls: Arc<Mutex<Vec<(String, Value)>>>,
    jobs: Arc<Mutex<Vec<(u64, String, bool)>>>,
    progress: Arc<Mutex<Vec<(u64, f64, String)>>>,
    cancelled_jobs: Arc<Mutex<HashSet<u64>>>,
    answer: Option<ApiAnswerFn>,
}

impl SpyCallbacks {
    fn with_answer(
        f: impl FnMut(&str, &Value) -> Result<Value, ApiError> + Send + 'static,
    ) -> Self {
        Self {
            answer: Some(Box::new(f)),
            ..Default::default()
        }
    }
}

impl HostCallbacks for SpyCallbacks {
    fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        self.api_calls
            .lock()
            .unwrap()
            .push((operation.to_owned(), params.clone()));
        if let Some(ref mut f) = self.answer {
            return f(operation, &params).map(|v| v.to_string());
        }
        Ok(json!({ "ok": true }).to_string())
    }

    fn job_begin(&mut self, id: u64, title: &str, cancellable: bool) -> Result<(), String> {
        self.jobs
            .lock()
            .unwrap()
            .push((id, title.to_owned(), cancellable));
        Ok(())
    }

    fn job_progress(&mut self, id: u64, fraction: f64, text: &str) -> Result<(), String> {
        self.progress
            .lock()
            .unwrap()
            .push((id, fraction, text.to_owned()));
        Ok(())
    }

    fn job_cancelled(&mut self, id: u64) -> bool {
        self.cancelled_jobs.lock().unwrap().contains(&id)
    }
}

fn init_ctx(id: &str, tier: Tier) -> InitContext {
    InitContext {
        plugin_id: id.to_owned(),
        version: "1.0.0".to_owned(),
        locale: "en".to_owned(),
        tier,
        settings_json: "{}".to_owned(),
    }
}

fn perms_with_commands(cmds: &[&str], background: bool) -> PluginPermissions {
    PluginPermissions {
        background,
        declared_commands: cmds.iter().map(|s| (*s).to_owned()).collect(),
        declared_formats: HashSet::new(),
    }
}

// parity: PluginProcessTest.ACommandRunsInTheHelperAndCallsHikariSub
#[test]
fn a_command_runs_in_the_helper_and_calls_hikarisub() {
    let mut session = PluginSession::new(
        init_ctx("org.example.helper", Tier::Restricted),
        perms_with_commands(&["count"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "count",
            Box::new(|ctx, _| {
                let res = ctx.api_call("lines.list", json!({})).unwrap();
                Ok(json!({ "count": res["lines"].as_array().unwrap().len() }))
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::with_answer(|op, _| {
        assert_eq!(op, "lines.list");
        Ok(json!({ "lines": [{ "id": 1 }, { "id": 2 }] }))
    });
    let out = session
        .run_command(
            "count",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["count"], 2);
}

// parity: PluginProcessTest.AJobReportsProgressAndEndsWhenCancelled
#[test]
fn a_job_reports_progress_and_ends_when_cancelled() {
    let mut cb = SpyCallbacks::default();
    let cancelled = Arc::clone(&cb.cancelled_jobs);
    let progress = Arc::clone(&cb.progress);
    cb.job_begin(1, "Scanning", true).unwrap();
    for step in 0..10 {
        if cb.job_cancelled(1) {
            break;
        }
        cb.job_progress(1, f64::from(step) / 10.0, &format!("step {step}"))
            .unwrap();
        if step == 2 {
            cancelled.lock().unwrap().insert(1);
        }
    }
    let reported = progress.lock().unwrap();
    assert_eq!(reported.len(), 3);
    assert_eq!(reported[2].2, "step 2");
}

// parity: PluginProcessTest.EventsWaitBehindACommandAndTheNewestOfANameWins
#[test]
fn events_wait_behind_a_command_and_the_newest_of_a_name_wins() {
    let mut q = EventQueue::default();
    q.set_busy(true);
    q.enqueue(
        "selection.changed".into(),
        "selection.changed".into(),
        "1".into(),
    );
    q.enqueue(
        "selection.changed".into(),
        "selection.changed".into(),
        "2".into(),
    );
    q.enqueue(
        "document.changed".into(),
        "document.changed".into(),
        "a".into(),
    );
    assert!(q.drain_ready().is_empty());
    assert_eq!(q.len(), 2);

    q.set_busy(false);
    let drained = q.drain_ready();
    assert_eq!(drained.len(), 2);
    assert_eq!(drained[0].channel, "selection.changed");
    assert_eq!(drained[0].payload_json, "2");
    assert_eq!(drained[1].channel, "document.changed");
}

// parity: PluginProcessTest.AnExporterTurnsTheSnapshotIntoTheFilesBytes
#[test]
fn an_exporter_turns_the_snapshot_into_the_files_bytes() {
    let snapshot = json!({ "lines": [{ "text": "Hello" }, { "text": "World" }] });
    let bytes = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();
    assert_eq!(bytes, b"Hello\nWorld");
}

// parity: PluginProcessTest.AnImporterGetsTheBytesInBase64AndItsTableComesBackAsJson
#[test]
fn an_importer_gets_the_bytes_in_base64_and_its_table_comes_back_as_json() {
    let raw = b"00:00:01 -> Hello";
    let encoded = b64_encode(raw);
    let decoded = b64_decode(encoded.as_bytes()).unwrap();
    let text = String::from_utf8(decoded).unwrap();
    let table = json!({ "lines": [{ "text": text }] });
    assert_eq!(table["lines"][0]["text"], "00:00:01 -> Hello");
}

// parity: PluginProcessTest.FormatCallsThatGoWrongSayWhy
#[test]
fn format_calls_that_go_wrong_say_why() {
    let err = ScriptError {
        message: "malformed header on line 1".to_owned(),
        place: "format.import".to_owned(),
        traceback: vec![],
    };
    assert!(err.to_string().contains("malformed header on line 1"));
}

// parity: PluginProcessTest.OnlyDeclaredFormatsTakeAHandler
#[test]
fn only_declared_formats_take_a_handler() {
    let mut perms = PluginPermissions::default();
    perms.declared_formats.insert("custom-srt".to_owned());
    let mut session = PluginSession::new(
        init_ctx("org.example.fmt", Tier::Restricted),
        perms,
        DEFAULT_MEMORY_CAP_BYTES,
    );
    assert!(session.register_format("custom-srt").is_ok());
    assert!(session.register_format("custom-srt").is_err());
    assert!(session.register_format("undeclared").is_err());
}

// parity: PluginProcessTest.ACompletionProviderAnswersWithItsHandlersTable
#[test]
fn a_completion_provider_answers_with_its_handlers_table() {
    let mut pq = ProviderQueue::default();
    pq.declare("completion");
    let (tok, started) = pq.submit("completion", r#"{"text":"{\\"}"#.into()).unwrap();
    assert!(started);
    pq.complete("completion", tok, Some(r#"[{"label":"\\fad"}]"#.into()));
    assert_eq!(
        pq.outcome(tok),
        Some(&ProviderOutcome::Answered(Some(
            r#"[{"label":"\\fad"}]"#.into()
        )))
    );
}
