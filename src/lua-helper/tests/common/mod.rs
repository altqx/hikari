#![allow(dead_code)]

use hikari_ass::load_ass;
use hikari_automation::{LuaScriptHost, RunOutcome, ScriptHostEvent, ServiceHandler};
use hikari_document::{DocumentSession, Selection};
use hikari_lua_protocol::MacroSnapshot;
use hikari_subtitle::{Document, LineId};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MACRO_SCRIPT: &str = "\
[Script Info]
Title: macro
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three
";

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

pub fn helper_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-lua-helper"))
}

pub fn include_dir() -> String {
    repo_root()
        .join("Automation/automation/Include")
        .to_string_lossy()
        .into_owned()
}

pub fn autoload_dir() -> PathBuf {
    repo_root().join("Automation/automation/Autoload")
}

pub fn fixture(name: &str) -> String {
    repo_root()
        .join("tests/backends/lua-fixtures")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-{prefix}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
pub struct RunRecord {
    pub outcome: Option<RunOutcome>,
    pub message: String,
    pub log: Vec<String>,
    pub tasks: Vec<String>,
    pub progress: Vec<f64>,
    pub withdrawn: usize,
    pub unavailable: Option<String>,
}

pub struct Harness {
    pub host: LuaScriptHost,
    pub rec: Arc<Mutex<RunRecord>>,
}

impl Harness {
    pub fn load(script: impl Into<String>) -> Self {
        Self::load_with(script, None, include_dir(), String::new())
    }

    pub fn load_with(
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
            let mut r = rec_cb.lock().unwrap_or_else(|e| e.into_inner());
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

    pub fn macro_idx(&self, name: &str) -> i32 {
        self.host
            .info()
            .macros
            .iter()
            .position(|m| m.name == name)
            .unwrap_or_else(|| panic!("no macro named {name:?}")) as i32
    }

    pub fn reset_record(&self) {
        let mut r = self.rec.lock().unwrap();
        r.outcome = None;
        r.message.clear();
        r.log.clear();
        r.tasks.clear();
        r.progress.clear();
    }

    pub fn run_to_end(&self, name: &str) -> bool {
        self.run_snapshot(name, &MacroSnapshot::default(), false)
    }

    pub fn run_snapshot(&self, name: &str, snapshot: &MacroSnapshot, validate_first: bool) -> bool {
        self.run_snapshot_timeout(name, snapshot, validate_first, Duration::from_secs(10))
    }

    pub fn run_snapshot_timeout(
        &self,
        name: &str,
        snapshot: &MacroSnapshot,
        validate_first: bool,
        timeout: Duration,
    ) -> bool {
        self.reset_record();
        if !self
            .host
            .run(self.macro_idx(name), snapshot, validate_first)
        {
            return false;
        }
        self.host.wait_finished(timeout).is_some()
    }

    pub fn outcome(&self) -> Option<RunOutcome> {
        self.rec.lock().unwrap().outcome
    }

    pub fn message(&self) -> String {
        self.rec.lock().unwrap().message.clone()
    }

    pub fn logs(&self) -> Vec<String> {
        self.rec.lock().unwrap().log.clone()
    }

    pub fn tasks(&self) -> Vec<String> {
        self.rec.lock().unwrap().tasks.clone()
    }
}

pub fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

pub fn open_session(ass: &str) -> DocumentSession {
    DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false)
}

pub fn macro_session() -> DocumentSession {
    open_session(MACRO_SCRIPT)
}

pub fn dialogue_texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

pub fn line_id(session: &DocumentSession, index: usize) -> LineId {
    session.document().lines().nth(index).unwrap().id
}

pub fn select_lines(active: LineId, selected: &[LineId]) -> Selection {
    Selection {
        active: Some(active),
        anchor: Some(active),
        extent: selected.last().copied().or(Some(active)),
        selected: selected.iter().copied().collect::<BTreeSet<_>>(),
    }
}
