#![allow(dead_code)]

use hikari_ass::load_ass;
use hikari_automation::{
    AegisubFrameTimes, LuaNodeHelperOptions, LuaScriptHost, MacroMediaPort, ProjectProperties,
    RunOutcome, ScriptHostEvent, ScriptHostState, ServiceHandler, VideoFrame, VideoSize,
};
use hikari_document::{DocumentSession, Selection};
use hikari_lua_protocol::{DialogValue, DialogValueType, MacroSnapshot, dialog_value_type};
use hikari_os_hooks::lua_node_sandbox;
use hikari_subtitle::{Document, LineId};
use serde_json::Value as JsonValue;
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

pub fn disable_depctrl_updater(automation: &Path) {
    let config_dir = automation.join("config");
    std::fs::create_dir_all(&config_dir).expect("create config dir");
    std::fs::write(
        config_dir.join("l0.DependencyControl.json"),
        r#"{"config":{"updaterEnabled":false}}"#,
    )
    .expect("write depctrl config");
}

pub fn make_automation_dir(root: &Path) -> PathBuf {
    let automation = root.join("Automation");
    for sub in ["log", "autosave", "temp"] {
        std::fs::create_dir_all(automation.join(sub)).expect("create automation subdir");
    }
    disable_depctrl_updater(&automation);
    automation
}

pub const ONLY_THE_NODE_ENVIRONMENT: &str = "io == nil and os == nil and require == nil and load == nil and loadstring == nil and \
     dofile == nil and loadfile == nil and debug == nil and ffi == nil and jit == nil and aegisub == nil and \
     getfenv == nil and setfenv == nil and collectgarbage == nil and package == nil and coroutine == nil and \
     math.random == nil and math.randomseed == nil and string.dump == nil and getmetatable('') == false and \
     leftover == nil and string.upper ~= nil and _G.i == i and bit.band(6, 3) == 2 and table.concat({'a', 'b'}) == 'ab' and \
     ('x'):rep(2) == 'xx' and math.floor(2.5) == 2 and type(pairs) == 'function'";

pub fn node_helper_options() -> LuaNodeHelperOptions {
    let helper = helper_path();
    let sandbox = lua_node_sandbox(&helper);
    LuaNodeHelperOptions::new(helper, sandbox)
}

pub struct FixtureVideo {
    pub starts: Vec<i64>,
    keyframes: Vec<i64>,
    frame_shown: i64,
}

impl FixtureVideo {
    pub fn new(keyframes: Vec<i64>, frame_shown: i64) -> Self {
        Self {
            starts: (0..2398).map(|i| i * 1001 / 24).collect(),
            keyframes,
            frame_shown,
        }
    }
}

impl MacroMediaPort for FixtureVideo {
    fn frame_times(&self) -> Option<AegisubFrameTimes> {
        AegisubFrameTimes::from_frame_starts(self.starts.clone())
    }

    fn video_size(&self) -> Option<VideoSize> {
        Some(VideoSize {
            width: 1920,
            height: 1080,
            ar_x: 16,
            ar_y: 9,
        })
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        Some(self.keyframes.clone())
    }

    fn frame(
        &mut self,
        _frame: i64,
        _with_subtitles: bool,
        reply: Box<dyn FnOnce(Option<VideoFrame>)>,
    ) {
        reply(None);
    }

    fn audio_selection(&self) -> Option<(i64, i64)> {
        None
    }

    fn project(&self) -> Option<ProjectProperties> {
        Some(ProjectProperties {
            video_frame_shown: self.frame_shown,
            ..ProjectProperties::default()
        })
    }

    fn file_name(&self) -> Option<String> {
        None
    }
}

pub fn dialog_value(kind: &str, value: &JsonValue) -> Option<DialogValue> {
    match dialog_value_type(kind) {
        DialogValueType::Text => Some(DialogValue::Text(value.as_str().unwrap_or("").to_owned())),
        DialogValueType::Integer => Some(DialogValue::Integer(value.as_i64().unwrap_or(0) as i32)),
        DialogValueType::Number => Some(DialogValue::Number(value.as_f64().unwrap_or(0.0))),
        DialogValueType::Boolean => Some(DialogValue::Boolean(value.as_bool().unwrap_or(false))),
        DialogValueType::None => None,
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

pub fn record_events(host: &LuaScriptHost) -> Arc<Mutex<RunRecord>> {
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
    rec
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
        Self::load_with_env(script, services, include, compile_cache, Vec::new())
    }

    pub fn load_with_env(
        script: impl Into<String>,
        services: Option<ServiceHandler>,
        include: String,
        compile_cache: String,
        extra_env: Vec<(String, String)>,
    ) -> Self {
        let host = LuaScriptHost::new(helper_path(), script, include, 3);
        host.set_service_handler(services);
        host.set_compile_cache(compile_cache);
        host.set_extra_env(extra_env);
        let rec = record_events(&host);
        host.load();
        let _ = host.wait_loaded(Duration::from_secs(30));
        Self { host, rec }
    }

    #[track_caller]
    pub fn assert_ready(&self) {
        assert_eq!(
            self.host.state(),
            ScriptHostState::Ready,
            "{}",
            self.host.last_error()
        );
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
