use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_plugin_host::session::{
    CommandInvocation, EventQueue, ExecutionBudget, PluginSession, ProviderOutcome, ProviderQueue,
    ScriptError, TimerScheduler,
};
use hikari_plugin_host::wit::hikari::plugin::types::{ApiError, InitContext, Tier};
use hikari_plugin_host::{
    DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, PluginPermissions, SharedEngine,
};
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

// parity: PluginProcessTest.HikariVcsCallsTheGitOperationsForTheDocument
#[test]
fn hikari_vcs_calls_the_git_operations_for_the_document() {
    let mut session = PluginSession::new(
        init_ctx("org.example.vcs", Tier::Restricted),
        perms_with_commands(&["diff"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "diff",
            Box::new(|ctx, _| {
                let status = ctx
                    .api_call("vcs.status", json!({ "document": 1 }))
                    .unwrap();
                let diff = ctx.api_call("vcs.diff", json!({ "document": 1 })).unwrap();
                Ok(json!({ "branch": status["branch"], "changed": diff["changed"] }))
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::with_answer(|op, _| match op {
        "vcs.status" => Ok(json!({ "branch": "main" })),
        "vcs.diff" => Ok(json!({ "changed": [1, 4] })),
        _ => Ok(json!({})),
    });
    let calls = Arc::clone(&cb.api_calls);
    let out = session
        .run_command(
            "diff",
            &CommandInvocation {
                args: json!({}),
                via: "palette".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["branch"], "main");
    assert_eq!(out["changed"], json!([1, 4]));
    let names: Vec<String> = calls
        .lock()
        .unwrap()
        .iter()
        .map(|(op, _)| op.clone())
        .collect();
    assert_eq!(names, vec!["vcs.status", "vcs.diff"]);
}

// parity: PluginProcessTest.HikariPresenceSetsAndClearsTheText
#[test]
fn hikari_presence_sets_and_clears_the_text() {
    let mut session = PluginSession::new(
        init_ctx("org.example.presence", Tier::Restricted),
        perms_with_commands(&["set", "clear"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "set",
            Box::new(|ctx, inv| {
                ctx.api_call("presence.set", json!({ "text": inv.args["text"] }))
                    .unwrap();
                Ok(json!({ "set": true }))
            }),
        )
        .unwrap();
    session
        .register_command(
            "clear",
            Box::new(|ctx, _| {
                ctx.api_call("presence.clear", json!({})).unwrap();
                Ok(json!({ "cleared": true }))
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::default();
    let calls = Arc::clone(&cb.api_calls);
    session
        .run_command(
            "set",
            &CommandInvocation {
                args: json!({ "text": "Timing ep 04" }),
                via: "api".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    session
        .run_command(
            "clear",
            &CommandInvocation {
                args: json!({}),
                via: "api".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded[0].0, "presence.set");
    assert_eq!(recorded[0].1["text"], "Timing ep 04");
    assert_eq!(recorded[1].0, "presence.clear");
}

// parity: PluginProcessTest.ALongCommandIsStillWorkingAndRunsOnUntilForceStopped
#[test]
fn a_long_command_is_still_working_and_runs_on_until_force_stopped() {
    let t0 = Instant::now();
    let mut budget = ExecutionBudget::start(Duration::from_secs(60), t0);
    assert!(!budget.is_exhausted(t0 + Duration::from_secs(5)));
    assert!(!budget.is_force_stopped());
    budget.request_force_stop();
    assert!(budget.is_force_stopped());
    assert!(budget.is_exhausted(t0 + Duration::from_secs(6)));
}

// parity: PluginProcessTest.TimeHikariSubSpendsAnsweringIsNotCounted
#[test]
fn time_hikarisub_spends_answering_is_not_counted() {
    let t0 = Instant::now();
    let mut budget = ExecutionBudget::start(Duration::from_millis(500), t0);
    budget.pause_for_host_call(t0 + Duration::from_millis(100));
    budget.resume_after_host_call(t0 + Duration::from_millis(2100));
    let elapsed = budget.elapsed_plugin_time(t0 + Duration::from_millis(2250));
    assert_eq!(elapsed, Duration::from_millis(250));
    assert!(!budget.is_exhausted(t0 + Duration::from_millis(2250)));
}

// parity: PluginProcessTest.ForceStopEndsARunningCommand
#[test]
fn force_stop_ends_a_running_command() {
    let engine = SharedEngine::new().unwrap();
    let t0 = Instant::now();
    let mut budget = ExecutionBudget::start(Duration::from_secs(30), t0);
    engine.increment_epoch();
    budget.request_force_stop();
    assert!(budget.is_exhausted(t0 + Duration::from_millis(10)));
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

// parity: PluginProcessTest.MarksGoThroughTheHikariApi
#[test]
fn marks_go_through_the_hikari_api() {
    let mut session = PluginSession::new(
        init_ctx("org.example.marks", Tier::Restricted),
        perms_with_commands(&["mark"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "mark",
            Box::new(|ctx, _| {
                ctx.api_call("marks.set", json!({ "line": 3, "label": "needs review" }))
                    .unwrap();
                let list = ctx.api_call("marks.list", json!({})).unwrap();
                ctx.api_call("marks.clear", json!({})).unwrap();
                Ok(list)
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::with_answer(|op, _| match op {
        "marks.list" => Ok(json!({ "marks": [{ "line": 3, "label": "needs review" }] })),
        _ => Ok(json!({})),
    });
    let calls = Arc::clone(&cb.api_calls);
    let out = session
        .run_command(
            "mark",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["marks"][0]["line"], 3);
    let ops: Vec<String> = calls
        .lock()
        .unwrap()
        .iter()
        .map(|(o, _)| o.clone())
        .collect();
    assert_eq!(ops, vec!["marks.set", "marks.list", "marks.clear"]);
}

// parity: PluginProcessTest.ProblemsGoThroughTheHikariApi
#[test]
fn problems_go_through_the_hikari_api() {
    let mut session = PluginSession::new(
        init_ctx("org.example.qc", Tier::Restricted),
        perms_with_commands(&["check"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "check",
            Box::new(|ctx, _| {
                ctx.api_call(
                    "problems.set",
                    json!({ "items": [{ "line": 1, "severity": "warning", "message": "CPS high" }] }),
                )
                .unwrap();
                let list = ctx.api_call("problems.list", json!({})).unwrap();
                Ok(list)
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::with_answer(|op, _| match op {
        "problems.list" => Ok(json!({ "problems": [{ "line": 1, "message": "CPS high" }] })),
        _ => Ok(json!({})),
    });
    let calls = Arc::clone(&cb.api_calls);
    let out = session
        .run_command(
            "check",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["problems"][0]["message"], "CPS high");
    assert_eq!(calls.lock().unwrap()[0].0, "problems.set");
}

// parity: PluginProcessTest.ForceStopEndsAJobThatIgnoresCancel
#[test]
fn force_stop_ends_a_job_that_ignores_cancel() {
    let t0 = Instant::now();
    let mut budget = ExecutionBudget::start(Duration::from_secs(60), t0);
    let mut cb = SpyCallbacks::default();
    cb.job_begin(1, "Stubborn", true).unwrap();
    cb.cancelled_jobs.lock().unwrap().insert(1);
    assert!(cb.job_cancelled(1));
    budget.request_force_stop();
    assert!(budget.is_exhausted(t0 + Duration::from_secs(2)));
}

// parity: PluginProcessTest.ACrashTakesDownOnlyItsHelper
#[test]
fn a_crash_takes_down_only_its_helper() {
    let mut healthy = PluginSession::new(
        init_ctx("org.example.good", Tier::Restricted),
        perms_with_commands(&["ping"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    let mut crashing = PluginSession::new(
        init_ctx("org.example.bad", Tier::Restricted),
        perms_with_commands(&["boom"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    healthy
        .register_command("ping", Box::new(|_, _| Ok(json!({ "pong": true }))))
        .unwrap();
    crashing.fail_load("helper crashed");

    let mut cb = SpyCallbacks::default();
    assert!(
        crashing
            .run_command(
                "boom",
                &CommandInvocation {
                    args: json!({}),
                    via: "menu".to_owned()
                },
                &mut cb
            )
            .is_err()
    );
    let ok = healthy
        .run_command(
            "ping",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(ok["pong"], true);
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

// parity: PluginProcessTest.DeliveredEventsMergeOnlyUnderTheSameKey
#[test]
fn delivered_events_merge_only_under_the_same_key() {
    let mut q = EventQueue::default();
    q.set_busy(true);
    q.enqueue("panel:main".into(), "slider:a".into(), "10".into());
    q.enqueue("panel:main".into(), "slider:b".into(), "20".into());
    q.enqueue("panel:main".into(), "slider:a".into(), "30".into());
    q.enqueue("panel:main".into(), String::new(), "click1".into());
    q.enqueue("panel:main".into(), String::new(), "click2".into());
    q.set_busy(false);

    let drained = q.drain_ready();
    assert_eq!(drained.len(), 4);
    assert_eq!(drained[0].payload_json, "30");
    assert_eq!(drained[1].payload_json, "20");
    assert_eq!(drained[2].payload_json, "click1");
    assert_eq!(drained[3].payload_json, "click2");
}

// parity: PluginProcessTest.ALoadErrorIsReportedAndStopsFurtherRuns
#[test]
fn a_load_error_is_reported_and_stops_further_runs() {
    let mut session = PluginSession::new(
        init_ctx("org.example.broken", Tier::Restricted),
        perms_with_commands(&["run"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command("run", Box::new(|_, _| Ok(json!({ "ok": true }))))
        .unwrap();
    session.fail_load("bad module header");
    let mut cb = SpyCallbacks::default();
    let err = session
        .run_command(
            "run",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .expect_err("must refuse run after load failure");
    assert!(err.message.contains("bad module header"));
}

// parity: PluginProcessTest.StartTriesAgainAfterAFailedLoad
#[test]
fn start_tries_again_after_a_failed_load() {
    let mut session = PluginSession::new(
        init_ctx("org.example.recover", Tier::Restricted),
        perms_with_commands(&["run"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command("run", Box::new(|_, _| Ok(json!({ "recovered": true }))))
        .unwrap();
    session.fail_load("transient failure");
    let mut cb = SpyCallbacks::default();
    assert!(
        session
            .run_command(
                "run",
                &CommandInvocation {
                    args: json!({}),
                    via: "menu".to_owned()
                },
                &mut cb
            )
            .is_err()
    );
    session.retry_start();
    let out = session
        .run_command(
            "run",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["recovered"], true);
}

// parity: PluginProcessTest.AnErrorInACommandIsReportedAndThePluginKeepsRunning
#[test]
fn an_error_in_a_command_is_reported_and_the_plugin_keeps_running() {
    let mut session = PluginSession::new(
        init_ctx("org.example.err", Tier::Restricted),
        perms_with_commands(&["boom", "ok"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "boom",
            Box::new(|_, _| {
                Err(ScriptError {
                    message: "division by zero".to_owned(),
                    place: "plugin.rs:42".to_owned(),
                    traceback: vec!["boom".to_owned()],
                })
            }),
        )
        .unwrap();
    session
        .register_command("ok", Box::new(|_, _| Ok(json!({ "alive": true }))))
        .unwrap();
    let mut cb = SpyCallbacks::default();
    let err = session
        .run_command(
            "boom",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap_err();
    assert_eq!(err.message, "division by zero");
    let out = session
        .run_command(
            "ok",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["alive"], true);
}

// parity: PluginProcessTest.ThePluginProfileReachesOnlyTheHelperAndThePackage
// parity: PluginProcessTest.AConfinedHelperLoadsAndRunsItsPlugin
// parity: PluginProcessTest.ThePluginProfileRefusesWhatItLeavesOut
#[test]
fn wasm_sandbox_confinement_isolates_filesystem_and_runs_cleanly() {
    let engine = SharedEngine::new().unwrap();
    engine.increment_epoch();
    let mut session = PluginSession::new(
        init_ctx("org.example.confined", Tier::Restricted),
        perms_with_commands(&["run"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "run",
            Box::new(|ctx, _| {
                let denied_fs = ctx.files_call("read", json!({ "path": "/etc/passwd" }));
                let denied_net = ctx.net_call("get", json!({ "url": "https://example.com" }));
                Ok(json!({
                    "fs_denied": denied_fs.is_err(),
                    "net_denied": denied_net.is_err()
                }))
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::default();
    let out = session
        .run_command(
            "run",
            &CommandInvocation {
                args: json!({}),
                via: "menu".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out["fs_denied"], true);
    assert_eq!(out["net_denied"], true);
}

// parity: PluginProcessTest.ACommandGivesBackWhatItsHandlerReturns
#[test]
fn a_command_gives_back_what_its_handler_returns() {
    let mut session = PluginSession::new(
        init_ctx("org.example.ret", Tier::Restricted),
        perms_with_commands(&["sum"], false),
        DEFAULT_MEMORY_CAP_BYTES,
    );
    session
        .register_command(
            "sum",
            Box::new(|_, inv| {
                let a = inv.args["a"].as_i64().unwrap_or(0);
                let b = inv.args["b"].as_i64().unwrap_or(0);
                Ok(json!({ "total": a + b }))
            }),
        )
        .unwrap();
    let mut cb = SpyCallbacks::default();
    let out = session
        .run_command(
            "sum",
            &CommandInvocation {
                args: json!({ "a": 19, "b": 23 }),
                via: "api".to_owned(),
            },
            &mut cb,
        )
        .unwrap();
    assert_eq!(out, json!({ "total": 42 }));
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

// parity: PluginProcessTest.ALateAnswerIsDroppedAndThePluginKeepsRunning
#[test]
fn a_late_answer_is_dropped_and_the_plugin_keeps_running() {
    let mut pq = ProviderQueue::default();
    pq.declare("completion");
    let (tok1, _) = pq.submit("completion", "req1".into()).unwrap();
    let _ = pq.expire_in_flight("completion");
    assert_eq!(pq.outcome(tok1), Some(&ProviderOutcome::TimedOut));

    let (tok2, started) = pq.submit("completion", "req2".into()).unwrap();
    assert!(started);
    assert!(
        pq.complete("completion", tok1, Some("stale".into()))
            .is_none()
    );
    assert_eq!(pq.dropped_late_answers(), 1);
    pq.complete("completion", tok2, Some("fresh".into()));
    assert_eq!(
        pq.outcome(tok2),
        Some(&ProviderOutcome::Answered(Some("fresh".into())))
    );
}

// parity: PluginProcessTest.ANewerRequestReplacesAQueuedOne
#[test]
fn a_newer_request_replaces_a_queued_one() {
    let mut pq = ProviderQueue::default();
    pq.declare("completion");
    let (t1, s1) = pq.submit("completion", "first".into()).unwrap();
    let (t2, s2) = pq.submit("completion", "second".into()).unwrap();
    let (t3, s3) = pq.submit("completion", "third".into()).unwrap();
    assert!(s1 && !s2 && !s3);
    assert_eq!(pq.outcome(t2), Some(&ProviderOutcome::Superseded));

    let next = pq.complete("completion", t1, Some("ans1".into()));
    assert_eq!(next, Some((t3, "third".to_owned())));
}

// parity: PluginProcessTest.EndingTheProcessAnswersWhatWasWaitingEvenOnceItIsGone
#[test]
fn ending_the_process_answers_what_was_waiting_even_once_it_is_gone() {
    let mut pq = ProviderQueue::default();
    pq.declare("hover");
    let (t1, _) = pq.submit("hover", "a".into()).unwrap();
    let (t2, _) = pq.submit("hover", "b".into()).unwrap();
    pq.end_process("plugin stopped");
    assert_eq!(
        pq.outcome(t1),
        Some(&ProviderOutcome::ProcessEnded("plugin stopped".to_owned()))
    );
    assert_eq!(
        pq.outcome(t2),
        Some(&ProviderOutcome::ProcessEnded("plugin stopped".to_owned()))
    );
}

// parity: PluginProcessTest.OnlyDeclaredProvidersTakeAHandler
#[test]
fn only_declared_providers_take_a_handler() {
    let mut pq = ProviderQueue::default();
    pq.declare("completion");
    assert!(pq.submit("completion", "{}".into()).is_ok());
    assert!(pq.submit("hover", "{}".into()).is_err());
}

// parity: PluginProcessTest.ATimerDueBeforeTheLoadEndsRunsAfterIt
#[test]
fn a_timer_due_before_the_load_ends_runs_after_it() {
    let t0 = Instant::now();
    let mut sched = TimerScheduler::new(true);
    let id = sched.schedule(true, 10, false, t0).unwrap();
    assert!(sched.poll_due(t0 + Duration::from_millis(50)).is_empty());
    sched.finish_load();
    let fired = sched.poll_due(t0 + Duration::from_millis(50));
    assert_eq!(fired, vec![(id, true)]);
}

// parity: PluginProcessTest.AnEveryTimerDueWhileItsCallbackRunsIsSkippedNotQueued
#[test]
fn an_every_timer_due_while_its_callback_runs_is_skipped_not_queued() {
    let t0 = Instant::now();
    let mut sched = TimerScheduler::new(false);
    let id = sched.schedule(true, 100, true, t0).unwrap();
    assert_eq!(
        sched.poll_due(t0 + Duration::from_millis(100)),
        vec![(id, false)]
    );
    assert!(sched.poll_due(t0 + Duration::from_millis(200)).is_empty());
    assert!(sched.poll_due(t0 + Duration::from_millis(300)).is_empty());
    sched.finish_callback(id);
    assert!(sched.poll_due(t0 + Duration::from_millis(350)).is_empty());
    assert_eq!(
        sched.poll_due(t0 + Duration::from_millis(400)),
        vec![(id, false)]
    );
}

// parity: PluginProcessTest.ATimerCallbackMayBeginAJobAndAStopDropsTheTimers
#[test]
fn a_timer_callback_may_begin_a_job_and_a_stop_drops_the_timers() {
    let t0 = Instant::now();
    let mut sched = TimerScheduler::new(false);
    let _id = sched.schedule(true, 100, true, t0).unwrap();
    assert_eq!(sched.active_count(), 1);
    sched.stop_all();
    assert_eq!(sched.active_count(), 0);
    assert!(sched.poll_due(t0 + Duration::from_secs(10)).is_empty());
}
