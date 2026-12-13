mod common;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_automation::{
    DialogReply, LuaScriptHost, RunOutcome, ScriptHostEvent, ScriptHostState, ServiceHandler,
    apply_macro_result, snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection};
use hikari_lua_protocol::{
    DialogRequest, DialogResult, DialogValue, MacroSnapshot, PROTOCOL_VERSION,
    initial_dialog_result,
};
use hikari_subtitle::Document;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn helper_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-lua-helper"))
}

fn include_dir() -> String {
    repo_root()
        .join("Automation/automation/Include")
        .to_string_lossy()
        .into_owned()
}

fn fixture(name: &str) -> String {
    repo_root()
        .join("tests/backends/lua-fixtures")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn edgeblur_script() -> String {
    repo_root()
        .join("Automation/automation/Autoload/macro-1-edgeblur.lua")
        .to_string_lossy()
        .into_owned()
}

#[derive(Default)]
struct RunRecord {
    outcome: Option<RunOutcome>,
    message: String,
    log: Vec<String>,
    tasks: Vec<String>,
    progress: Vec<f64>,
    withdrawn: usize,
    unavailable: Option<String>,
}

struct Harness {
    host: LuaScriptHost,
    rec: Arc<Mutex<RunRecord>>,
}

impl Harness {
    fn load(script: impl Into<String>) -> Self {
        Self::load_with(script, None, include_dir(), String::new())
    }

    fn load_with(
        script: impl Into<String>,
        services: Option<ServiceHandler>,
        include: String,
        compile_cache: String,
    ) -> Self {
        let host = LuaScriptHost::new(helper_path(), script, include, 3);
        host.set_service_handler(services);
        host.set_compile_cache(compile_cache);
        let rec = Arc::new(Mutex::new(RunRecord::default()));
        let rec_cb = Arc::clone(&rec);
        host.set_listener(Arc::new(move |ev| {
            let mut r = rec_cb.lock().unwrap();
            match ev {
                ScriptHostEvent::Logged { text, .. } => r.log.push(text),
                ScriptHostEvent::Task(t) => r.tasks.push(t),
                ScriptHostEvent::Progress(p) => r.progress.push(p),
                ScriptHostEvent::DialogWithdrawn => r.withdrawn += 1,
                ScriptHostEvent::Unavailable(reason) => r.unavailable = Some(reason),
                ScriptHostEvent::Finished { outcome, message } => {
                    r.outcome = Some(outcome);
                    r.message = message;
                }
                _ => {}
            }
        }));
        host.load();
        let _ = host.wait_loaded(Duration::from_secs(10));
        Self { host, rec }
    }

    fn macro_idx(&self, name: &str) -> i32 {
        self.host
            .info()
            .macros
            .iter()
            .position(|m| m.name == name)
            .unwrap_or_else(|| panic!("no macro named {name:?}")) as i32
    }

    fn reset_record(&self) {
        *self.rec.lock().unwrap() = RunRecord::default();
    }

    fn run_to_end(&self, name: &str) -> bool {
        self.run_snapshot(name, &MacroSnapshot::default(), false)
    }

    fn run_snapshot(&self, name: &str, snapshot: &MacroSnapshot, validate_first: bool) -> bool {
        self.reset_record();
        if !self
            .host
            .run(self.macro_idx(name), snapshot, validate_first)
        {
            return false;
        }
        self.host.wait_finished(Duration::from_secs(10)).is_some()
    }

    fn outcome(&self) -> Option<RunOutcome> {
        self.rec.lock().unwrap().outcome
    }

    fn message(&self) -> String {
        self.rec.lock().unwrap().message.clone()
    }

    fn logs(&self) -> Vec<String> {
        self.rec.lock().unwrap().log.clone()
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn open_session(ass: &str) -> DocumentSession {
    DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false)
}

fn dialogue_texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

// parity: LuaHelper.LoadsTheUnchangedBundledEdgeblurScript
#[test]
fn loads_the_unchanged_bundled_edgeblur_script() {
    let h = Harness::load(edgeblur_script());
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let info = h.host.info();
    assert_eq!(info.name, "Add edgeblur");
    assert_eq!(
        info.description,
        "A demo macro showing how to do simple line modification in Automation 4"
    );
    assert_eq!(info.author, "Niels Martin Hansen");
    assert_eq!(info.version, "1");
    assert_eq!(info.macros.len(), 1);
    assert_eq!(info.macros[0].name, "Add edgeblur");
    assert_eq!(info.macros[0].description, "");
    assert!(!info.macros[0].has_validate);
}

// parity: LuaHelper.IncompatibleProtocolIsRefusedBeforeAnyScriptRuns
#[test]
fn incompatible_protocol_is_refused_before_any_script_runs() {
    let host = LuaScriptHost::with_protocol_version(
        helper_path(),
        edgeblur_script(),
        include_dir(),
        3,
        (PROTOCOL_VERSION + 1) as u16,
    );
    host.load();
    let st = host.wait_loaded(Duration::from_secs(10));
    assert_eq!(st, ScriptHostState::LoadFailed);
    assert!(host.last_error().contains("protocol"));
}

// parity: LuaHelper.ScriptGlobalsAndMetadataUseLegacyCoercions
#[test]
fn script_globals_and_metadata_use_legacy_coercions() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let info = h.host.info();
    assert_eq!(info.name, "Host fixture");
    assert_eq!(info.description, "42");
    assert_eq!(info.author, "tests");
    assert!(!info.macros.is_empty());
}

// parity: LuaHelper.DialogRoundTripPreservesCoercionsFalseAndNil
#[test]
fn dialog_round_trip_preserves_coercions_false_and_nil() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    h.host.set_dialog_handler(Some(Arc::new(|req, reply| {
        let mut res = initial_dialog_result(&req);
        res.pressed = 0;
        reply(res);
    })));
    assert!(h.run_to_end("Dialog"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let logs = h.logs();
    assert!(!logs.is_empty());
    assert!(logs[0].contains("button=string:Go"), "{logs:?}");
}

// parity: LuaHelper.DefaultButtonsReturnEmptyStringOrFalse
#[test]
fn default_buttons_return_empty_string_or_false() {
    let h = Harness::load(fixture("host-fixture.lua"));
    let pressed = Arc::new(Mutex::new(0i32));
    let pressed_cb = Arc::clone(&pressed);
    h.host.set_dialog_handler(Some(Arc::new(move |req, reply| {
        assert!(req.buttons.is_empty());
        let mut res = initial_dialog_result(&req);
        res.pressed = *pressed_cb.lock().unwrap();
        reply(res);
    })));

    assert!(h.run_to_end("Default buttons"));
    assert_eq!(
        h.logs().first().map(String::as_str),
        Some("button=string: e=string:x")
    );

    *pressed.lock().unwrap() = 1;
    assert!(h.run_to_end("Default buttons"));
    assert_eq!(
        h.logs().first().map(String::as_str),
        Some("button=boolean:false e=string:x")
    );

    *pressed.lock().unwrap() = -1;
    assert!(h.run_to_end("Default buttons"));
    assert_eq!(
        h.logs().first().map(String::as_str),
        Some("button=boolean:false e=string:x")
    );
}

// parity: LuaHelper.ColourAndNumberControlsFollowTheLegacyCoercions
#[test]
fn colour_and_number_controls_follow_the_legacy_coercions() {
    let h = Harness::load(fixture("host-fixture.lua"));
    let asked = Arc::new(Mutex::new(None::<DialogRequest>));
    let asked_cb = Arc::clone(&asked);
    h.host.set_dialog_handler(Some(Arc::new(move |req, reply| {
        *asked_cb.lock().unwrap() = Some(req.clone());
        let mut res = initial_dialog_result(&req);
        res.pressed = 0;
        reply(res);
    })));

    assert!(h.run_to_end("Controls"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let req = asked.lock().unwrap().clone().expect("asked");
    let c = &req.controls;
    assert_eq!(c[0].text, "#FF0000");
    assert_eq!(c[1].text, "#00FF00");
    assert_eq!(c[2].text, "#800000FF");
    assert_eq!(c[3].text, "#FF0000");
    assert_eq!(c[4].text, "#0F0000");
    assert_eq!(c[5].text, "#000000");
    assert_eq!(c[6].int_value, 10);
    assert_eq!(c[7].number, 0.0);
    assert_eq!(c[7].step, 0.5);
    assert_eq!(
        h.logs(),
        vec![
            "button=string:OK al=string:&H40& alpha=string:#800000FF ass=string:#FF0000 clamped=number:10 \
             decimal=string:#FF0000 f=number:0 html=string:#00FF00 junk=string:#000000 lower=string:#0F0000 \
             tb=string:multi"
        ]
    );
}

// parity: LuaHelper.MalformedDialogResultFailsTheRun
#[test]
fn malformed_dialog_result_fails_the_run() {
    let h = Harness::load(fixture("host-fixture.lua"));
    h.host.set_dialog_handler(Some(Arc::new(|_, reply| {
        reply(DialogResult {
            pressed: 0,
            values: vec![DialogValue::Integer(42)],
        });
    })));
    assert!(h.run_to_end("Default buttons"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message().contains("malformed dialog result"),
        "{}",
        h.message()
    );
}

// parity: LuaHelper.UnknownControlClassIsAScriptError
#[test]
fn unknown_control_class_is_a_script_error() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert!(h.run_to_end("Bad dialog"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message().contains("bad control table entry"),
        "{}",
        h.message()
    );
}

// parity: LuaHelper.ScriptStateIsKeptBetweenInvocations
#[test]
fn script_state_is_kept_between_invocations() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert!(h.run_to_end("Count"));
    assert_eq!(h.logs(), vec!["runs=1", "level one"]);
    assert!(h.run_to_end("Count"));
    assert_eq!(h.logs().first().map(String::as_str), Some("runs=2"));
}

// parity: LuaHelper.CrashMarksTheScriptUnavailableWithoutRerun
#[test]
fn crash_marks_the_script_unavailable_without_rerun() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert!(h.run_to_end("Count"));
    assert!(h.run_to_end("Crash"));
    assert_eq!(h.outcome(), Some(RunOutcome::HelperLost));
    assert!(wait_until(Duration::from_secs(5), || {
        h.rec.lock().unwrap().unavailable.is_some()
    }));
    assert_eq!(h.host.state(), ScriptHostState::Unavailable);
    let session = h.host.session();
    assert!(!h.host.run(0, &MacroSnapshot::default(), false));

    h.host.restart();
    assert_eq!(
        h.host.wait_loaded(Duration::from_secs(10)),
        ScriptHostState::Ready
    );
    assert!(h.host.session() > session);
    assert!(h.run_to_end("Count"));
    assert_eq!(h.logs().first().map(String::as_str), Some("runs=1"));
}

// parity: LuaHelper.ScriptCancelEndsTheRunCancelled
#[test]
fn script_cancel_ends_the_run_cancelled() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert!(h.run_to_end("Cancel self"));
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
}

// parity: LuaHelper.HostCancelIsLatchedEvenWhenTheScriptReturns
#[test]
fn host_cancel_is_latched_even_when_the_script_returns() {
    let h = Harness::load(fixture("host-fixture.lua"));
    h.reset_record();
    assert!(h.host.run(
        h.macro_idx("Wait for cancel"),
        &MacroSnapshot::default(),
        false
    ));
    h.host.cancel();
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
    assert_eq!(h.logs(), vec!["saw cancel"]);
}

// parity: LuaHelper.CancelWhileADialogWaitsWithdrawsItAndDropsTheLateAnswer
#[test]
fn cancel_while_a_dialog_waits_withdraws_it_and_drops_the_late_answer() {
    let h = Harness::load(fixture("host-fixture.lua"));
    let pending: Arc<Mutex<Option<(DialogRequest, DialogReply)>>> = Arc::new(Mutex::new(None));
    let pending_cb = Arc::clone(&pending);
    h.host.set_dialog_handler(Some(Arc::new(move |req, reply| {
        *pending_cb.lock().unwrap() = Some((req, reply));
    })));
    h.reset_record();
    assert!(h.host.run(
        h.macro_idx("Default buttons"),
        &MacroSnapshot::default(),
        false
    ));
    assert!(wait_until(Duration::from_secs(5), || {
        pending.lock().unwrap().is_some()
    }));
    h.host.cancel();
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
    assert_eq!(h.rec.lock().unwrap().withdrawn, 1);

    let (req, reply) = pending.lock().unwrap().take().expect("pending");
    reply(initial_dialog_result(&req));

    assert!(h.run_to_end("Count"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok));
}

// parity: LuaHelper.ScriptOutputGoesToDiagnosticsNotTheProtocol
#[test]
fn script_output_goes_to_diagnostics_not_the_protocol() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert!(h.run_to_end("Noisy"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["still framed"]);
    assert_eq!(h.rec.lock().unwrap().progress, vec![10.0, 50.0]);
    assert!(wait_until(Duration::from_secs(5), || {
        String::from_utf8_lossy(&h.host.diagnostics()).contains("on stderr")
    }));
    let diag = String::from_utf8_lossy(&h.host.diagnostics()).into_owned();
    assert!(diag.contains("print on stdout"), "{diag}");
    assert!(diag.contains("io.write on stdout"), "{diag}");
}

// parity: LuaHelper.RuntimeErrorCarriesATraceback
#[test]
fn runtime_error_carries_a_traceback() {
    let h = Harness::load(fixture("host-fixture.lua"));
    assert!(h.run_to_end("Error"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    let msg = h.message();
    assert!(msg.contains("\nscript failure\n"), "{msg}");
    assert!(!msg.contains("[string \""), "{msg}");
    assert!(
        msg.contains(&format!("File \"{}\", line ", fixture("host-fixture.lua"))),
        "{msg}"
    );
}

// parity: LuaHelper.EdgeblurAppliesToTheSelectedLinesAsOneUndoStep
#[test]
fn edgeblur_applies_to_the_selected_lines_as_one_undo_step() {
    let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
               Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
               Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
               Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n";
    let mut session = open_session(ass);
    let id1 = session.document().lines().nth(1).unwrap().id;
    session.set_selection(Selection {
        active: Some(id1),
        anchor: Some(id1),
        extent: Some(id1),
        selected: std::collections::BTreeSet::from([id1]),
    });
    let h = Harness::load(edgeblur_script());
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot("Add edgeblur", &snapshot, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let result = h.host.last_result().expect("result");
    apply_macro_result(&mut session, &snapshot, &result, "Add edgeblur", "").expect("apply");
    assert_eq!(dialogue_texts(&session), vec!["one", "{\\be1}two"]);
    session.undo();
    assert_eq!(dialogue_texts(&session), vec!["one", "two"]);
}

// parity: LuaHelper.LineExtraIsReadWrittenAndSaved
#[test]
fn line_extra_is_read_written_and_saved() {
    let script = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
                  Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                  Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0=1}one\n\
                  Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{=1}two\n\
                  \n[Aegisub Extradata]\nData: 0,k,efirst\nData: 1,k,esecond\n";
    let mut session = open_session(script);
    let h = Harness::load(fixture("extra.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot("Set", &snapshot, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    apply_macro_result(
        &mut session,
        &snapshot,
        &h.host.last_result().unwrap(),
        "Set",
        "",
    )
    .expect("apply");
    let saved = String::from_utf8(encode_ass(
        session.document().parts(),
        SaveOptions::default(),
    ))
    .expect("utf8");
    assert!(saved.contains(",,{=1=2=3}one\n"), "{saved}");
    assert!(saved.contains(",,two\n"), "{saved}");
    assert!(
        saved.contains("Data: 1,k,esecond\nData: 2,hikari.set,u93RC/G.]:#-\nData: 3,number,e5\n"),
        "{saved}"
    );

    let mut session2 = open_session(&saved);
    let snapshot2 = snapshot_for_macro(&mut session2).expect("snapshot2");
    assert!(h.run_snapshot("Check", &snapshot2, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());

    assert!(h.run_snapshot("Not a table", &snapshot2, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message().contains("dialogue extradata must be a table"),
        "{}",
        h.message()
    );
}

#[test]
fn delayed_cancel_breaks_jit_compiled_polling_loop() {
    let dir = common::TempDir::new("delayed-cancel");
    let script = dir.join("delayed-cancel.lua");
    std::fs::write(
        &script,
        "script_name = 'Delayed cancel'\n\
         aegisub.register_macro('Wait after warmup', '', function()\n\
             aegisub.debug.out('entered')\n\
             local spins = 0\n\
             while not aegisub.progress.is_cancelled() do\n\
                 spins = spins + 1\n\
             end\n\
             aegisub.debug.out('saw cancel spins=%d', spins)\n\
         end)\n",
    )
    .expect("write delayed-cancel script");

    let h = Harness::load(script.to_string_lossy().into_owned());
    h.reset_record();
    assert!(h.host.run(
        h.macro_idx("Wait after warmup"),
        &MacroSnapshot::default(),
        false
    ));
    assert!(
        wait_until(Duration::from_secs(5), || {
            h.logs().iter().any(|l| l == "entered")
        }),
        "macro did not enter polling loop"
    );
    std::thread::sleep(Duration::from_millis(80));
    h.host.cancel();
    assert!(
        h.host.wait_finished(Duration::from_secs(10)).is_some(),
        "delayed cancel timed out after loop warmup"
    );
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
    let logs = h.logs();
    let saw = logs
        .iter()
        .find_map(|l| l.strip_prefix("saw cancel spins="))
        .expect("macro should log after exiting cancel loop");
    let spins: u64 = saw.parse().expect("spin count");
    assert!(
        spins > 1000,
        "expected loop warmup past JIT threshold, got spins={spins}"
    );
}

#[test]
fn throttled_task_updates_advance_inside_jit_compiled_loop() {
    let dir = common::TempDir::new("task-clock-loop");
    let script = dir.join("task-clock-loop.lua");
    std::fs::write(
        &script,
        "script_name = 'Task clock loop'\n\
         aegisub.register_macro('Hot task loop', '', function()\n\
             aegisub.progress.task('start')\n\
             local i = 0\n\
             while not aegisub.progress.is_cancelled() do\n\
                 for _ = 1, 200000 do\n\
                     i = i + 1\n\
                     aegisub.progress.task('tick ' .. i)\n\
                 end\n\
             end\n\
         end)\n",
    )
    .expect("write task-clock-loop script");

    let h = Harness::load(script.to_string_lossy().into_owned());
    h.reset_record();
    assert!(h.host.run(
        h.macro_idx("Hot task loop"),
        &MacroSnapshot::default(),
        false
    ));
    assert!(
        wait_until(Duration::from_secs(5), || {
            let tasks = h.rec.lock().unwrap().tasks.clone();
            tasks.first().map(String::as_str) == Some("start")
                && tasks.iter().any(|t| t.starts_with("tick "))
        }),
        "throttled task updates did not advance inside JIT-compiled loop: {:?}",
        h.rec.lock().unwrap().tasks
    );
    h.host.cancel();
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
}
