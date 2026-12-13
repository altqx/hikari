use hikari_automation::{AliasProblem, AutomationManager, RunOutcome, ScriptHostState};
use hikari_lua_protocol::{MacroSnapshot, ScriptState, ScriptStatus};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT_FOR_CANCEL: i32 = 4;
const CRASH_MACRO: i32 = 5;
const STUCK_MACRO: i32 = 10;
const COUNT_MACRO: i32 = 2;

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

fn temp_dir(tag: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hikari-b10-mgr-{}-{}-{id}",
        std::process::id(),
        tag
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn status_of(manager: &AutomationManager, path: &str) -> ScriptStatus {
    manager
        .scripts()
        .into_iter()
        .find(|s| s.path == path)
        .unwrap_or_default()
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

fn wait_settled(manager: &AutomationManager, path: &str) -> bool {
    wait_until(Duration::from_secs(10), || {
        status_of(manager, path).state != ScriptState::Loading
    })
}

// parity: Manager.TheBuiltinTemplaterLoadsWithoutAFile
#[test]
fn the_builtin_templater_loads_without_a_file() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let builtin = hikari_automation::BUILTIN_KARAOKE_TEMPLATER;
    manager.load(builtin);
    assert!(wait_settled(&manager, builtin));
    let s = status_of(&manager, builtin);
    assert_eq!(s.state, ScriptState::Ready, "{}", s.error);
    assert_eq!(s.info.name, "Karaoke Templater");
    assert_eq!(s.info.macros.len(), 2);
    assert_eq!(s.info.macros[0].name, "Apply karaoke template");
    assert_eq!(
        s.info.macros[1].name,
        "Apply karaoke template to selected lines"
    );
    assert!(s.info.macros[0].has_validate && s.info.macros[1].has_validate);
    assert!(!manager.modified_since_load(builtin));
    assert!(manager.reload(builtin));
    assert!(wait_settled(&manager, builtin));
    assert_eq!(status_of(&manager, builtin).state, ScriptState::Ready);
}

// parity: Manager.ScriptsKeepLoadOrderAndMacrosRegistrationOrder
#[test]
fn scripts_keep_load_order_and_macros_registration_order() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    let b = edgeblur_script();
    manager.load(&a);
    manager.load(&b);
    assert!(
        wait_settled(&manager, &a),
        "{}",
        status_of(&manager, &a).error
    );
    assert!(
        wait_settled(&manager, &b),
        "{}",
        status_of(&manager, &b).error
    );
    assert_eq!(
        status_of(&manager, &a).state,
        ScriptState::Ready,
        "{}",
        status_of(&manager, &a).error
    );
    assert_eq!(
        status_of(&manager, &b).state,
        ScriptState::Ready,
        "{}",
        status_of(&manager, &b).error
    );

    let scripts = manager.scripts();
    assert_eq!(scripts.len(), 2);
    assert_eq!(scripts[0].path, a);
    assert_eq!(scripts[1].path, b);

    let macros = manager.registry().macros();
    assert!(macros.len() >= 10);
    assert_eq!(macros[0].name, "Dialog");
    assert_eq!(macros[2].name, "Count");
    assert_eq!(macros[2].legacy_alias(), "host-fixture.lua:2");
    assert_eq!(
        macros.last().expect("last").legacy_alias(),
        "macro-1-edgeblur.lua:0"
    );

    let resolved = manager.registry().resolve("host-fixture.lua:2", None);
    let ident = resolved.identity.expect("resolved");
    assert_eq!(ident.name, "Count");
    assert!(!ident.script_sha256.is_empty());
}

// parity: Manager.ReloadIsVisibleAndRunsTheTopLevelAgain
#[test]
fn reload_is_visible_and_runs_the_top_level_again() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs);
    manager.set_log_hook(Arc::new(move |_, text, _| {
        logs_cb.lock().unwrap().push(text.to_owned());
    }));

    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);

    assert!(manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        !manager.busy() && !logs.lock().unwrap().is_empty()
    }));
    assert_eq!(
        logs.lock().unwrap().first().map(String::as_str),
        Some("runs=1")
    );

    assert!(manager.reload(&a));
    assert_eq!(status_of(&manager, &a).generation, 2);
    assert!(wait_settled(&manager, &a));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);

    logs.lock().unwrap().clear();
    assert!(manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        !manager.busy() && !logs.lock().unwrap().is_empty()
    }));
    assert_eq!(
        logs.lock().unwrap().first().map(String::as_str),
        Some("runs=1")
    );
}

// parity: Manager.MissingScriptsAreListedWithTheirReason
#[test]
fn missing_scripts_are_listed_with_their_reason() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let missing = fixture("no-such-script.lua");
    manager.load(&missing);
    assert!(wait_settled(&manager, &missing));
    let st = status_of(&manager, &missing);
    assert_eq!(st.state, ScriptState::LoadFailed);
    assert!(!st.error.is_empty());
    assert_eq!(
        manager
            .registry()
            .resolve("no-such-script.lua:0", None)
            .problem,
        Some(AliasProblem::MissingScript)
    );
}

// parity: Manager.OneMacroRunsApplicationWide
#[test]
fn one_macro_runs_application_wide() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    let b = edgeblur_script();
    manager.load(&a);
    manager.load(&b);
    assert!(wait_settled(&manager, &a));
    assert!(wait_settled(&manager, &b));

    assert!(manager.run(&a, WAIT_FOR_CANCEL, &MacroSnapshot::default(), false));
    assert!(manager.busy());
    assert!(!manager.run(&b, 0, &MacroSnapshot::default(), false));
    assert!(!manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));

    manager.cancel();
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
    assert!(manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
}

// parity: Manager.ACrashIsolatesItsScript
#[test]
fn a_crash_isolates_its_script() {
    let dir = temp_dir("crash");
    let second = dir.join("counter.lua");
    std::fs::write(
        &second,
        "n = 0\naegisub.register_macro('Count', '', function() n = n + 1 aegisub.debug.out('n=%d', n) end)\n",
    )
    .unwrap();
    let a = fixture("host-fixture.lua");
    let b = second.to_string_lossy().into_owned();

    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs);
    let b_match = b.clone();
    manager.set_log_hook(Arc::new(move |path, text, _| {
        if path == b_match {
            logs_cb.lock().unwrap().push(text.to_owned());
        }
    }));

    manager.load(&a);
    manager.load(&b);
    assert!(wait_settled(&manager, &a));
    assert!(wait_settled(&manager, &b));

    assert!(manager.run(&b, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
    assert!(manager.run(&a, CRASH_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        status_of(&manager, &a).state == ScriptState::Unavailable
    }));
    assert_eq!(status_of(&manager, &b).state, ScriptState::Ready);

    assert!(manager.run(&b, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        !manager.busy() && logs.lock().unwrap().len() == 2
    }));
    assert_eq!(*logs.lock().unwrap(), vec!["n=1", "n=2"]);
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: Manager.TheTraceLevelFiltersDebugOutput
#[test]
fn the_trace_level_filters_debug_output() {
    let dir = temp_dir("trace");
    let script = dir.join("levels.lua");
    std::fs::write(
        &script,
        "aegisub.register_macro('Levels', '', function() aegisub.debug.out(3, 'three') aegisub.debug.out(4, 'four') end)\n",
    )
    .unwrap();
    let path = script.to_string_lossy().into_owned();

    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs);
    manager.set_log_hook(Arc::new(move |_, text, level| {
        logs_cb.lock().unwrap().push(format!("{level} {text}"));
    }));

    manager.load(&path);
    assert!(wait_settled(&manager, &path));
    assert!(manager.run(&path, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
    assert_eq!(*logs.lock().unwrap(), vec!["3 three"]);

    let generation = status_of(&manager, &path).generation;
    manager.set_trace_level(4);
    assert_eq!(status_of(&manager, &path).generation, generation + 1);
    assert!(wait_settled(&manager, &path));

    logs.lock().unwrap().clear();
    assert!(manager.run(&path, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
    assert_eq!(*logs.lock().unwrap(), vec!["3 three", "4 four"]);

    manager.set_trace_level(4);
    assert_eq!(status_of(&manager, &path).generation, generation + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: Manager.PerScriptProcessCostIsMeasured
#[test]
fn per_script_process_cost_is_measured() {
    let dir = temp_dir("cost");
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let mut paths = Vec::new();
    for i in 0..6 {
        let p = dir.join(format!("script{i}.lua"));
        std::fs::write(&p, "aegisub.register_macro('Macro', '', function() end)\n").unwrap();
        let s = p.to_string_lossy().into_owned();
        manager.load(&s);
        paths.push(s);
    }
    let mut pids = BTreeSet::new();
    for p in &paths {
        assert!(wait_settled(&manager, p));
        let host = manager.host(p).expect("host");
        assert_eq!(host.state(), ScriptHostState::Ready);
        let pid = host.process_id();
        assert!(pid > 0);
        assert!(host.load_ms() >= 0.0);
        pids.insert(pid);
    }
    assert_eq!(pids.len(), paths.len());
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: Manager.ACooperativeCancelNeedsNoForceStop
#[test]
fn a_cooperative_cancel_needs_no_force_stop() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    manager.set_grace_period(300);
    let outcome = Arc::new(Mutex::new(None::<RunOutcome>));
    let outcome_cb = Arc::clone(&outcome);
    manager.set_run_finished_hook(Arc::new(move |_, o, _| {
        *outcome_cb.lock().unwrap() = Some(o);
    }));

    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert!(manager.run(&a, WAIT_FOR_CANCEL, &MacroSnapshot::default(), false));
    manager.cancel();
    assert!(wait_until(Duration::from_secs(10), || {
        outcome.lock().unwrap().is_some()
    }));
    assert_eq!(*outcome.lock().unwrap(), Some(RunOutcome::Cancelled));
    assert!(!status_of(&manager, &a).force_stop_offered);
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);
}

// parity: Manager.AStuckNativeCallIsOfferedForceStopButNeverKilledAutomatically
#[test]
fn a_stuck_native_call_is_offered_force_stop_but_never_killed_automatically() {
    let dir = temp_dir("stuck");
    let other = dir.join("other.lua");
    std::fs::write(
        &other,
        "n = 0\naegisub.register_macro('Count', '', function() n = n + 1 aegisub.debug.out('n=%d', n) end)\n",
    )
    .unwrap();
    let a = fixture("host-fixture.lua");
    let b = other.to_string_lossy().into_owned();

    let mut manager = AutomationManager::new(helper_path(), include_dir());
    manager.set_grace_period(300);
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs);
    let b_match = b.clone();
    manager.set_log_hook(Arc::new(move |path, text, _| {
        if path == b_match {
            logs_cb.lock().unwrap().push(text.to_owned());
        }
    }));
    let outcome = Arc::new(Mutex::new(None::<RunOutcome>));
    let outcome_cb = Arc::clone(&outcome);
    let a_match = a.clone();
    manager.set_run_finished_hook(Arc::new(move |path, o, _| {
        if path == a_match {
            *outcome_cb.lock().unwrap() = Some(o);
        }
    }));

    manager.load(&a);
    manager.load(&b);
    assert!(wait_settled(&manager, &a));
    assert!(wait_settled(&manager, &b));

    assert!(manager.run(&b, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));

    assert!(manager.run(&a, STUCK_MACRO, &MacroSnapshot::default(), false));
    let t = Instant::now();
    manager.cancel();
    assert!(!manager.force_stop(&a));
    assert!(wait_until(Duration::from_secs(5), || {
        status_of(&manager, &a).force_stop_offered
    }));
    assert!(t.elapsed() >= Duration::from_millis(250));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Running);
    assert!(outcome.lock().unwrap().is_none());

    assert!(manager.force_stop(&a));
    assert_eq!(*outcome.lock().unwrap(), Some(RunOutcome::ForceStopped));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Unavailable);
    assert!(!manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert_eq!(status_of(&manager, &b).state, ScriptState::Ready);

    assert!(manager.run(&b, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        !manager.busy() && logs.lock().unwrap().len() == 2
    }));
    assert_eq!(*logs.lock().unwrap(), vec!["n=1", "n=2"]);

    assert!(manager.reload(&a));
    assert!(wait_settled(&manager, &a));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: Manager.QuitTerminatesOnlyHelpersStillRunningAtTheDeadline
#[test]
fn quit_terminates_only_helpers_still_running_at_the_deadline() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert!(manager.run(&a, STUCK_MACRO, &MacroSnapshot::default(), false));
    let t = Instant::now();
    let terminated = manager.shutdown(500);
    assert!(t.elapsed() >= Duration::from_millis(450));
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(terminated, vec![a.clone()]);
    assert_eq!(status_of(&manager, &a).state, ScriptState::Unavailable);
    assert!(!manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
}

// parity: Manager.QuitWithCooperativeScriptsTerminatesNothing
#[test]
fn quit_with_cooperative_scripts_terminates_nothing() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert!(manager.run(&a, WAIT_FOR_CANCEL, &MacroSnapshot::default(), false));
    assert!(manager.shutdown(2_000).is_empty());
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);
}
