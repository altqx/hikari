mod common;

use hikari_automation::{
    DialogReply, LuaScriptHost, RunOutcome, ScriptHostEvent, ScriptHostState, ServiceHandler,
    content_sha256,
};
use hikari_helper_framing::{Header, encode, kind};
use hikari_helper_messages::Writer;
use hikari_lua_protocol::{
    Command, DialogRequest, DialogResult, DialogValue, MacroSnapshot, PROTOCOL_VERSION,
    ScriptGuard, encode_guard_into, initial_dialog_result,
};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Stdio;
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

#[test]
fn a_helper_whose_script_loops_ends_with_its_host() {
    let dir = common::TempDir::new("looping-script");
    let script = dir.join("loop.lua");
    let started = dir.join("started");
    std::fs::write(
        &script,
        format!(
            "io.open([[{}]], 'w'):close() while true do end",
            started.display()
        ),
    )
    .expect("write");
    let mut load = Writer::new();
    load.i32(Command::Load as i32)
        .str(script.to_string_lossy().as_bytes())
        .str(include_dir().as_bytes())
        .i32(3)
        .str(b"");
    encode_guard_into(&mut load, None);
    let frame = |kind, request, payload: &[u8]| {
        let header = Header {
            kind,
            session: 1,
            request,
            ..Header::default()
        };
        encode(&header, payload).expect("fits")
    };

    let mut helper = std::process::Command::new(helper_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .expect("starts");
    let mut host = helper.stdin.take().expect("piped");
    host.write_all(&frame(kind::WELCOME, 0, &[])).expect("sent");
    host.write_all(&frame(kind::REQUEST, 1, load.as_slice()))
        .expect("sent");
    let looping = wait_until(Duration::from_secs(20), || started.exists());
    drop(host);

    let ended = wait_until(Duration::from_secs(20), || {
        helper.try_wait().expect("known").is_some()
    });
    let _ = helper.kill();
    assert!(looping && ended);
}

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

#[test]
fn a_guarded_script_loads_code_only_from_approved_files_and_free_folders() {
    let folder = std::env::temp_dir().join(format!("hikari-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("free")).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let at = |name: &str| {
        let path = folder.join(name).to_string_lossy().replace('\\', "/");
        path.trim_start_matches("//?/").to_owned()
    };
    let library = format!("native{}", std::env::consts::DLL_SUFFIX);
    std::fs::write(folder.join(&library), "not a library").unwrap();
    std::fs::write(folder.join("free").join(&library), "not a library").unwrap();

    let load = |code: &str, approved: &[&str]| {
        let main = format!("script_name = 'Guarded'\ninclude('karaskel.lua')\n{code}\n");
        std::fs::write(folder.join("main.lua"), &main).unwrap();
        let host = LuaScriptHost::new(helper_path(), at("main.lua"), include_dir(), 3);
        let refused = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&refused);
        host.set_listener(Arc::new(move |event| {
            if let ScriptHostEvent::FileRefused(file) = event {
                seen.lock().unwrap().push(file.sha256);
            }
        }));
        host.set_compile_cache(at("cache"));
        host.set_guard(Some(ScriptGuard {
            free_folders: vec![include_dir(), at("free")],
            approved: [main.as_str()]
                .iter()
                .chain(approved)
                .map(|text| content_sha256(text.as_bytes()))
                .collect(),
        }));
        host.load();
        let state = host.wait_loaded(Duration::from_secs(10));
        let refused = refused.lock().unwrap().clone();
        (state, host.last_error(), refused)
    };

    let cases = [
        ("beside.lua", "include('beside.lua')".to_owned()),
        ("part.lua", "require('part')".to_owned()),
        ("moony.moon", "require('moony')".to_owned()),
        (
            "other.moon",
            format!("require('moonscript').dofile('{}')", at("other.moon")),
        ),
    ];
    for (file, code) in &cases {
        let approvals: [(&str, &[&str]); 3] =
            [("x = 1", &["x = 1"]), ("x = 2", &["x = 1"]), ("x = 1", &[])];
        for (written, approved) in approvals {
            std::fs::write(folder.join(file), written).unwrap();
            let (state, error, refused) = load(code, approved);
            let allowed = approved.contains(&written);
            assert_eq!(state == ScriptHostState::Ready, allowed, "{code}: {error}");
            if !allowed {
                assert!(error.contains(file), "{code}: {error}");
                assert_eq!(refused, [content_sha256(written.as_bytes())], "{code}");
            }
        }
    }

    let cpath = |dir: &str| {
        format!(
            "package.cpath = '{}/?{}'",
            at(dir),
            std::env::consts::DLL_SUFFIX
        )
    };
    let natives = [
        (format!("{} require('native')", cpath(".")), true),
        (format!("{} require('native.part')", cpath(".")), true),
        (
            format!("assert(package.loadlib('{}', 'open'))", at(&library)),
            true,
        ),
        (format!("require('ffi').load('{}')", at(&library)), true),
        (format!("{} require('native')", cpath("free")), false),
    ];
    for (code, refused) in &natives {
        let (state, error, _) = load(code, &[]);
        assert_eq!(state, ScriptHostState::LoadFailed, "{code}");
        assert_eq!(
            error.contains("native libraries run only"),
            *refused,
            "{code}: {error}"
        );
    }
    for code in ["dofile('beside.lua')", "loadfile('beside.lua')"] {
        assert_eq!(load(code, &[]).0, ScriptHostState::LoadFailed, "{code}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn an_invalid_regex_raises_its_compile_message() {
    let dir = common::TempDir::new("invalid-regex");
    let script = dir.join("invalid-regex.lua");
    std::fs::write(&script, "require('aegisub.re').compile('(')\n").expect("write script");

    let h = Harness::load(script.to_string_lossy().into_owned());
    assert_eq!(h.host.state(), ScriptHostState::LoadFailed);
    let error = h.host.last_error();
    assert!(error.contains("parenthes"), "{error}");
}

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
