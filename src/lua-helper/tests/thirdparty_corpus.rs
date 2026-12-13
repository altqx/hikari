mod common;

use common::{RunRecord, TempDir, helper_path, include_dir, repo_root};
use hikari_ass::load_ass;
use hikari_automation::{
    AegisubFrameTimes, AutomationPathContext, AutomationServiceRouter, ClipboardPort, DialogReply,
    LuaScriptHost, MacroMediaPort, ProjectProperties, RunOutcome, ScriptHostEvent, ScriptHostState,
    TextExtents, TextMeasurePort, VideoFrame, VideoSize, apply_macro_result, snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection};
use hikari_lua_protocol::{
    DialogRequest, DialogResult, DialogValue, DialogValueType, MacroSnapshot, dialog_value_type,
    initial_dialog_result,
};
use hikari_subtitle::{Document, LineId};
use serde_json::{Map, Value as JsonValue, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn fixture_dir() -> PathBuf {
    repo_root().join("tests/fixtures/automation-thirdparty")
}

fn copy_dir_all(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("create dst dir");
    for entry in std::fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if entry.file_type().expect("file_type").is_dir() {
            copy_dir_all(&path, &target);
        } else {
            std::fs::copy(&path, &target).expect("copy file");
        }
    }
}

#[derive(Clone)]
struct CorpusScript {
    project: String,
    file: String,
    available: bool,
}

struct StagedCorpus {
    _dir: TempDir,
    stage: PathBuf,
    scripts: Vec<CorpusScript>,
}

fn stage_corpus() -> StagedCorpus {
    let dir = TempDir::new("thirdparty-stage");
    let stage = dir.path().to_path_buf();
    std::fs::create_dir_all(stage.join("Autoload")).unwrap();
    std::fs::create_dir_all(stage.join("Include")).unwrap();
    copy_dir_all(Path::new(&include_dir()), &stage.join("Include"));

    let manifest_raw =
        std::fs::read_to_string(fixture_dir().join("manifest.json")).expect("read manifest");
    let manifest: JsonValue = serde_json::from_str(&manifest_raw).expect("parse manifest");
    let mut scripts = Vec::new();
    for project in manifest["projects"].as_array().expect("projects") {
        let id = project["id"].as_str().unwrap().to_owned();
        let included = project["included"].as_str().unwrap_or("");
        let directory = project["directory"].as_str().unwrap_or("");
        let committed = included == "committed";
        let root = fixture_dir().join(directory);
        for f in project["files"].as_array().expect("files") {
            let role = f["role"].as_str().unwrap_or("");
            if role == "licence" {
                continue;
            }
            let rel_path = f["path"].as_str().unwrap();
            let install = f["install"].as_str().unwrap();
            if committed {
                let dst = stage.join(install);
                if let Some(parent) = dst.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                std::fs::copy(root.join(rel_path), &dst).unwrap_or_else(|e| {
                    panic!(
                        "copy {} -> {}: {e}",
                        root.join(rel_path).display(),
                        dst.display()
                    )
                });
            }
            if role == "script" {
                let file_name = install.rsplit('/').next().unwrap_or(install).to_owned();
                scripts.push(CorpusScript {
                    project: id.clone(),
                    file: file_name,
                    available: committed,
                });
            }
        }
    }

    StagedCorpus {
        _dir: dir,
        stage,
        scripts,
    }
}

struct MemoryClipboard(String);

impl ClipboardPort for MemoryClipboard {
    fn text(&self) -> String {
        self.0.clone()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.0 = text.to_owned();
        true
    }
}

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents> {
        let size = style
            .get(2)
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(20.0);
        let points = text.bytes().filter(|&b| (b & 0xC0) != 0x80).count() as f64;
        Some(TextExtents {
            width: points * size / 2.0,
            height: size,
            descent: size / 5.0,
            ext_lead: 0.0,
        })
    }
}

struct FixtureVideo {
    starts: Vec<i64>,
}

impl FixtureVideo {
    fn new() -> Self {
        Self {
            starts: (0..2398).map(|i| i * 1001 / 24).collect(),
        }
    }
}

impl MacroMediaPort for FixtureVideo {
    fn frame_from_ms(&self, _ms: i64) -> Option<i64> {
        None
    }
    fn ms_from_frame(&self, _frame: i64) -> Option<i64> {
        None
    }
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
        Some(vec![0, 96, 336])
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
            video_frame_shown: 96,
            audio_file: String::new(),
            video_file: String::new(),
            keyframes_file: String::new(),
            timecodes_file: String::new(),
            video_zoom: 1.0,
        })
    }
    fn file_name(&self) -> Option<String> {
        None
    }
}

struct CorpusServices {
    clipboard: MemoryClipboard,
    measure: FixedMeasure,
    video: FixtureVideo,
    paths: AutomationPathContext,
}

struct CorpusEnv {
    work: TempDir,
    automation: PathBuf,
    services: Arc<Mutex<CorpusServices>>,
}

impl CorpusEnv {
    fn new() -> Self {
        let work = TempDir::new("thirdparty-work");
        let automation = work.join("Automation");
        for sub in ["log", "autosave", "temp", "config"] {
            std::fs::create_dir_all(automation.join(sub)).unwrap();
        }
        std::fs::write(
            automation.join("config/l0.DependencyControl.json"),
            r#"{"config": {"updaterEnabled": false}}"#,
        )
        .unwrap();

        let paths = AutomationPathContext {
            automation_dir: automation.to_string_lossy().into_owned(),
            dictionary_dir: work.join("Dictionary").to_string_lossy().into_owned(),
            windows: cfg!(windows),
            ..AutomationPathContext::default()
        };
        let services = Arc::new(Mutex::new(CorpusServices {
            clipboard: MemoryClipboard("fixture clipboard".to_owned()),
            measure: FixedMeasure,
            video: FixtureVideo::new(),
            paths,
        }));

        Self {
            work,
            automation,
            services,
        }
    }

    fn load_script(
        &self,
        stage: &Path,
        script_path: &Path,
        extra_env: Vec<(String, String)>,
    ) -> (LuaScriptHost, Arc<Mutex<RunRecord>>) {
        let host = LuaScriptHost::new(
            helper_path(),
            script_path.to_string_lossy().into_owned(),
            stage.join("Include").to_string_lossy().into_owned(),
            3,
        );
        host.set_extra_env(extra_env);
        let services = Arc::clone(&self.services);
        host.set_service_handler(Some(Arc::new(move |req, reply| {
            let mut s = services.lock().unwrap();
            let paths = s.paths.clone();
            let CorpusServices {
                clipboard,
                measure,
                video,
                ..
            } = &mut *s;
            let mut router = AutomationServiceRouter::new();
            router.set_clipboard(Some(clipboard));
            router.set_text_measure(Some(measure));
            router.set_media(Some(video));
            router.set_path_context(move || paths.clone());
            router.handle(&req, reply);
        })));
        let rec = Arc::new(Mutex::new(RunRecord::default()));
        let rec_cb = Arc::clone(&rec);
        host.set_listener(Arc::new(move |ev| {
            let mut r = rec_cb.lock().unwrap_or_else(|e| e.into_inner());
            match ev {
                ScriptHostEvent::Logged { text, .. } => r.log.push(text),
                ScriptHostEvent::Finished { outcome, message } => {
                    r.outcome = Some(outcome);
                    r.message = message;
                }
                _ => {}
            }
        }));
        host.load();
        let _ = host.wait_loaded(Duration::from_secs(30));
        (host, rec)
    }

    fn normalized(&self, stage: &Path, text: &str) -> String {
        let dirs = [
            stage.to_string_lossy().into_owned(),
            self.automation.to_string_lossy().into_owned(),
            fixture_dir().to_string_lossy().into_owned(),
        ];
        let refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        normalized_paths(text, &refs, cfg!(windows))
    }
}

fn replace_str(haystack: &str, needle: &str, replacement: &str, case_insensitive: bool) -> String {
    if needle.is_empty() {
        return haystack.to_owned();
    }
    if !case_insensitive {
        return haystack.replace(needle, replacement);
    }
    let hay_lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut pos = 0;
    while let Some(rel) = hay_lower[pos..].find(&needle_lower) {
        let hit = pos + rel;
        out.push_str(&haystack[pos..hit]);
        out.push_str(replacement);
        pos = hit + needle.len();
    }
    out.push_str(&haystack[pos..]);
    out
}

fn collapse_stage_slashes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if text[i..].starts_with("<stage>") {
            let start = i;
            let mut end = i + "<stage>".len();
            while end < bytes.len()
                && !matches!(
                    bytes[end],
                    b'"' | b'\'' | b'(' | b')' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                end += 1;
            }
            let mut prev_slash = false;
            for ch in text[start..end].chars() {
                if ch == '/' {
                    if !prev_slash {
                        out.push('/');
                        prev_slash = true;
                    }
                } else {
                    out.push(ch);
                    prev_slash = false;
                }
            }
            i = end;
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn replace_lua_chunk_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    let marker = "[string \"";
    while let Some(rel) = text[pos..].find(marker) {
        let start = pos + rel;
        let name_start = start + marker.len();
        if let Some(close_rel) = text[name_start..].find("\"]") {
            out.push_str(&text[pos..start]);
            out.push_str("[string \"<chunk>\"]");
            pos = name_start + close_rel + 2;
        } else {
            break;
        }
    }
    out.push_str(&text[pos..]);
    out
}

fn normalized_paths(text: &str, dirs: &[&str], windows: bool) -> String {
    let mut cur = if windows {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    };
    for &raw_dir in dirs {
        let dir = if windows {
            raw_dir.replace('\\', "/")
        } else {
            raw_dir.to_owned()
        };
        cur = replace_str(&cur, &dir, "<stage>", windows);
        if windows && dir.len() > 2 && dir.as_bytes()[1] == b':' {
            let spaced = format!("{} {}", &dir[..2], &dir[2..]);
            cur = replace_str(&cur, &spaced, "<stage>", true);
        }
    }
    let out = if windows {
        collapse_stage_slashes(&cur)
    } else {
        cur
    };
    replace_lua_chunk_names(&out)
}

fn expectations() -> JsonValue {
    let raw = std::fs::read_to_string(fixture_dir().join("expected.json")).expect("expected.json");
    serde_json::from_str(&raw).expect("parse expected.json")
}

fn expected_value<'a>(all: &'a JsonValue, section: &str, key: &str) -> Option<&'a JsonValue> {
    if cfg!(windows)
        && all["unobserved_platforms"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("windows")))
    {
        return None;
    }
    let plat_section = if cfg!(windows) {
        format!("{section}_windows")
    } else {
        format!("{section}_linux")
    };
    if let Some(v) = all.get(&plat_section).and_then(|o| o.get(key)) {
        if v.as_str() == Some("unobserved") {
            return None;
        }
        return Some(v);
    }
    all.get(section).and_then(|o| o.get(key))
}

fn strip_drawing_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find("\\p1") {
        let p1 = pos + rel;
        let Some(brace_rel) = text[p1..].find('}') else {
            break;
        };
        let after_brace = p1 + brace_rel + 1;
        if text[after_brace..].starts_with("m ") {
            out.push_str(&text[pos..after_brace]);
            out.push_str("<drawing>");
            let next_brace = text[after_brace..]
                .find('{')
                .map(|r| after_brace + r)
                .unwrap_or(text.len());
            pos = next_brace;
        } else {
            out.push_str(&text[pos..after_brace]);
            pos = after_brace;
        }
    }
    out.push_str(&text[pos..]);
    out
}

fn without_drawings(events: &[JsonValue]) -> Vec<JsonValue> {
    events
        .iter()
        .map(|ev| {
            let mut obj = ev.as_object().cloned().unwrap_or_default();
            if let Some(text) = obj.get("text").and_then(JsonValue::as_str) {
                obj.insert(
                    "text".to_owned(),
                    JsonValue::String(strip_drawing_text(text)),
                );
            }
            JsonValue::Object(obj)
        })
        .collect()
}

fn normalize_numbers(v: &JsonValue) -> JsonValue {
    match v {
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                json!(i)
            } else if let Some(u) = n.as_u64() {
                json!(u)
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    json!(f as i64)
                } else {
                    json!(f)
                }
            } else {
                v.clone()
            }
        }
        JsonValue::Array(arr) => JsonValue::Array(arr.iter().map(normalize_numbers).collect()),
        JsonValue::Object(map) => JsonValue::Object(
            map.iter()
                .map(|(k, val)| (k.clone(), normalize_numbers(val)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn sort_macros_by_name(mut obj: Map<String, JsonValue>) -> JsonValue {
    if let Some(JsonValue::Array(macros)) = obj.get_mut("macros") {
        macros.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    }
    JsonValue::Object(obj)
}

fn compare_record(all: &JsonValue, section: &str, key: &str, mut actual: Map<String, JsonValue>) {
    actual.remove("run");
    if all["random_drawings"]
        .get(key)
        .and_then(JsonValue::as_str)
        .is_some()
        && let Some(JsonValue::Array(events)) = actual.get("events")
    {
        let stripped = without_drawings(events);
        actual.insert("events".to_owned(), JsonValue::Array(stripped));
    }
    let Some(want) = expected_value(all, section, key) else {
        return;
    };
    if all["loaded_only"]
        .get(key)
        .and_then(JsonValue::as_str)
        .is_some()
    {
        assert_eq!(want["loaded"], actual["loaded"], "{section} {key}");
        return;
    }
    let (pinned, got) = if all["macros_unordered"]
        .get(key)
        .and_then(JsonValue::as_str)
        .is_some()
    {
        (
            sort_macros_by_name(want.as_object().cloned().unwrap_or_default()),
            sort_macros_by_name(actual),
        )
    } else {
        (want.clone(), JsonValue::Object(actual))
    };
    assert_eq!(
        normalize_numbers(&pinned),
        normalize_numbers(&got),
        "{section} {key}"
    );
}

fn fixture_session() -> DocumentSession {
    let bytes = std::fs::read(fixture_dir().join("fixture.ass")).expect("read fixture.ass");
    DocumentSession::new(Document::new(load_ass(&bytes).document), false)
}

fn events_json(snap: &MacroSnapshot) -> Vec<JsonValue> {
    snap.dialogues
        .iter()
        .map(|d| {
            let mut obj = Map::new();
            obj.insert("comment".to_owned(), json!(d.comment));
            obj.insert("layer".to_owned(), json!(d.layer));
            obj.insert("start_time".to_owned(), json!(d.start_ms));
            obj.insert("end_time".to_owned(), json!(d.end_ms));
            obj.insert("style".to_owned(), json!(d.style));
            obj.insert("actor".to_owned(), json!(d.actor));
            obj.insert("margin_l".to_owned(), json!(d.margin_l));
            obj.insert("margin_r".to_owned(), json!(d.margin_r));
            obj.insert("margin_t".to_owned(), json!(d.margin_v));
            obj.insert("effect".to_owned(), json!(d.effect));
            obj.insert("text".to_owned(), json!(d.text));
            if !d.extra.is_empty() {
                let extra: Map<String, JsonValue> =
                    d.extra.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                obj.insert("extra".to_owned(), JsonValue::Object(extra));
            }
            JsonValue::Object(obj)
        })
        .collect()
}

fn answer_dialog(request: &DialogRequest, entry: &JsonValue) -> DialogResult {
    let mut result = initial_dialog_result(request);
    let button = entry["button"].as_str().unwrap_or("");
    let default_labels = vec!["OK".to_owned(), "Cancel".to_owned()];
    let labels = if request.buttons.is_empty() {
        &default_labels
    } else {
        &request.buttons
    };
    for (i, label) in labels.iter().enumerate() {
        if label == button {
            result.pressed = i as i32;
        }
    }
    assert!(result.pressed >= 0, "no button {button:?}");
    let values = entry["values"].as_object();
    for (i, ctrl) in request.controls.iter().enumerate() {
        if ctrl.name.is_empty() {
            continue;
        }
        let Some(v) = values.and_then(|m| m.get(&ctrl.name)) else {
            continue;
        };
        match dialog_value_type(&ctrl.kind) {
            DialogValueType::Text => {
                result.values[i] = DialogValue::Text(v.as_str().unwrap_or("").to_owned());
            }
            DialogValueType::Integer => {
                result.values[i] = DialogValue::Integer(v.as_i64().unwrap_or(0) as i32);
            }
            DialogValueType::Number => {
                result.values[i] = DialogValue::Number(v.as_f64().unwrap_or(0.0));
            }
            DialogValueType::Boolean => {
                result.values[i] = DialogValue::Boolean(v.as_bool().unwrap_or(false));
            }
            DialogValueType::None => {}
        }
    }
    result
}

fn outcome_name(o: RunOutcome) -> &'static str {
    match o {
        RunOutcome::Ok => "ok",
        RunOutcome::Failed => "failed",
        RunOutcome::Cancelled => "cancelled",
        RunOutcome::HelperLost => "helper lost",
        RunOutcome::ForceStopped => "force stopped",
        RunOutcome::NotValid => "not valid",
    }
}

// parity: ThirdPartyCorpus.ScriptsLoadAsAutoloadDoes
#[test]
fn scripts_load_as_autoload_does() {
    let staged = stage_corpus();
    assert!(!staged.scripts.is_empty());
    let env = CorpusEnv::new();
    let all = expectations();

    for s in &staged.scripts {
        if !s.available {
            continue;
        }
        let (host, _rec) = env.load_script(
            &staged.stage,
            &staged.stage.join("Autoload").join(&s.file),
            Vec::new(),
        );
        let loaded = host.state() == ScriptHostState::Ready;
        assert!(
            loaded || host.state() == ScriptHostState::LoadFailed,
            "{}: {:?}",
            s.file,
            host.state()
        );
        let mut record = Map::new();
        record.insert("project".to_owned(), json!(s.project));
        record.insert("loaded".to_owned(), json!(loaded));
        if loaded {
            let info = host.info();
            record.insert("name".to_owned(), json!(info.name));
            record.insert("description".to_owned(), json!(info.description));
            record.insert("author".to_owned(), json!(info.author));
            record.insert("version".to_owned(), json!(info.version));
            let macros: Vec<JsonValue> = info
                .macros
                .iter()
                .map(|m| {
                    json!({
                        "name": m.name,
                        "description": m.description,
                        "validate": m.has_validate,
                        "is_active": m.has_is_active,
                    })
                })
                .collect();
            record.insert("macros".to_owned(), JsonValue::Array(macros));
        } else {
            let err = env.normalized(&staged.stage, &host.last_error());
            let head = err.split("\nstack traceback:").next().unwrap_or(&err);
            record.insert("error".to_owned(), json!(head));
        }
        compare_record(&all, "load", &s.file, record);
    }
}

// parity: ThirdPartyCorpus.FetchedProjectsAreAvailable
#[test]
fn fetched_projects_are_available() {
    let staged = stage_corpus();
    assert!(staged.scripts.iter().any(|s| s.available));
}

// parity: ThirdPartyCorpus.MacrosApplyToTheFixtureDocument
#[test]
fn macros_apply_to_the_fixture_document() {
    let staged = stage_corpus();
    let by_file: BTreeMap<String, CorpusScript> = staged
        .scripts
        .iter()
        .cloned()
        .map(|s| (s.file.clone(), s))
        .collect();
    let env = CorpusEnv::new();
    let all = expectations();
    let runs_raw = std::fs::read_to_string(fixture_dir().join("runs.json")).expect("runs.json");
    let runs_json: JsonValue = serde_json::from_str(&runs_raw).expect("parse runs.json");
    let runs = runs_json["runs"].as_array().expect("runs array");
    assert!(!runs.is_empty());

    for spec in runs {
        let file = spec["script"].as_str().unwrap();
        let macro_name = spec["macro"].as_str().unwrap();
        let key = format!("{file} | {macro_name}");
        let script = by_file
            .get(file)
            .unwrap_or_else(|| panic!("unknown script {file}"));
        if !script.available {
            continue;
        }
        let mut session = fixture_session();
        let before = snapshot_for_macro(&mut session).expect("before snapshot");
        let line_at = |ordinal: i64| LineId(before.dialogues[(ordinal - 1) as usize].id);
        let mut selected = BTreeSet::new();
        for o in spec["selection"].as_array().expect("selection") {
            selected.insert(line_at(o.as_i64().unwrap()));
        }
        let active = line_at(spec["active"].as_i64().unwrap());
        session.set_selection(Selection {
            active: Some(active),
            anchor: Some(active),
            extent: selected.iter().last().copied().or(Some(active)),
            selected,
        });

        let mut record = Map::new();
        record.insert("run".to_owned(), json!(key));
        let (host, rec) = env.load_script(
            &staged.stage,
            &staged.stage.join("Autoload").join(file),
            Vec::new(),
        );
        if host.state() != ScriptHostState::Ready {
            let err = env.normalized(&staged.stage, &host.last_error());
            let head = err.split('\n').next().unwrap_or(&err);
            record.insert("error".to_owned(), json!(head));
            compare_record(&all, "runs", &key, record);
            continue;
        }

        let idx = host
            .info()
            .macros
            .iter()
            .position(|m| m.name == macro_name)
            .unwrap_or_else(|| panic!("{key}: no such macro")) as i32;

        let dialogs = Arc::new(Mutex::new(Vec::<JsonValue>::new()));
        let dialogs_cb = Arc::clone(&dialogs);
        let answers = spec["dialogs"].as_array().cloned().unwrap_or_default();
        let key_cb = key.clone();
        host.set_dialog_handler(Some(Arc::new(
            move |req: DialogRequest, reply: DialogReply| {
                let controls: Vec<JsonValue> = req
                    .controls
                    .iter()
                    .map(|c| json!(format!("{}:{}", c.kind, c.name)))
                    .collect();
                let buttons: Vec<JsonValue> = req.buttons.iter().map(|b| json!(b)).collect();
                let n = {
                    let mut d = dialogs_cb.lock().unwrap();
                    d.push(json!({"controls": controls, "buttons": buttons}));
                    d.len() - 1
                };
                assert!(n < answers.len(), "{key_cb}: unexpected dialog");
                reply(answer_dialog(&req, &answers[n]));
            },
        )));

        let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
        {
            let mut r = rec.lock().unwrap();
            r.log.clear();
            r.outcome = None;
            r.message.clear();
        }
        assert!(host.run(idx, &snapshot, false));
        let (outcome, message) = host
            .wait_finished(Duration::from_secs(60))
            .unwrap_or_else(|| panic!("{key}: timed out"));
        record.insert("outcome".to_owned(), json!(outcome_name(outcome)));
        if outcome != RunOutcome::Ok {
            record.insert(
                "message".to_owned(),
                json!(env.normalized(&staged.stage, &message)),
            );
        }
        let log_lines: Vec<JsonValue> = rec.lock().unwrap().log.iter().map(|l| json!(l)).collect();
        record.insert("log".to_owned(), JsonValue::Array(log_lines));
        record.insert(
            "dialogs".to_owned(),
            JsonValue::Array(dialogs.lock().unwrap().clone()),
        );

        if outcome == RunOutcome::Ok
            && let Some(result) = host.last_result()
        {
            let steps = session.history_size();
            let applied = apply_macro_result(&mut session, &snapshot, &result, macro_name, "");
            record.insert("applied".to_owned(), json!(applied.is_ok()));
            record.insert(
                "undo_steps".to_owned(),
                json!(session.history_size().saturating_sub(steps)),
            );
            let after = snapshot_for_macro(&mut session).expect("after snapshot");
            record.insert("events".to_owned(), JsonValue::Array(events_json(&after)));
            let mut sel_out = Vec::new();
            let mut act_out = 0usize;
            for (i, d) in after.dialogues.iter().enumerate() {
                let id = LineId(d.id);
                if session.selection().selected.contains(&id) {
                    sel_out.push(json!(i + 1));
                }
                if session.selection().active == Some(id) {
                    act_out = i + 1;
                }
            }
            record.insert("selected".to_owned(), JsonValue::Array(sel_out));
            record.insert("active".to_owned(), json!(act_out));
            if session.history_size() > steps {
                assert!(session.undo());
                let restored = snapshot_for_macro(&mut session).expect("restored");
                assert_eq!(events_json(&restored), events_json(&before), "{key}");
            }
        }
        compare_record(&all, "runs", &key, record);
    }
}

// parity: ThirdPartyCorpus.CaptureProbeRunsTheCorpus
#[test]
fn capture_probe_runs_the_corpus() {
    let staged = stage_corpus();
    let env = CorpusEnv::new();
    let list_path = env.work.join("corpus.txt");
    let output_path = env.work.join("capture.jsonl");
    let mut list_content = String::new();
    let mut count = 0usize;
    for s in &staged.scripts {
        if s.available {
            list_content.push_str(
                &staged
                    .stage
                    .join("Autoload")
                    .join(&s.file)
                    .to_string_lossy(),
            );
            list_content.push('\n');
            count += 1;
        }
    }
    std::fs::write(&list_path, list_content).unwrap();

    let probe_path = repo_root().join("tests/fixtures/legacy-cases/automation/capture-probe.lua");
    let (host, _rec) = env.load_script(
        &staged.stage,
        &probe_path,
        vec![
            (
                "HIKARI_CAPTURE_OUT".to_owned(),
                output_path.to_string_lossy().into_owned(),
            ),
            (
                "HIKARI_CAPTURE_CORPUS".to_owned(),
                list_path.to_string_lossy().into_owned(),
            ),
            (
                "HIKARI_CAPTURE_RUNS".to_owned(),
                fixture_dir()
                    .join("runs.json")
                    .to_string_lossy()
                    .into_owned(),
            ),
            ("HIKARI_CAPTURE_AT_LOAD".to_owned(), "1".to_owned()),
        ],
    );
    assert_eq!(
        host.state(),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = host
        .info()
        .macros
        .iter()
        .position(|m| m.name.ends_with(" corpus"))
        .expect("corpus macro") as i32;
    let mut session = fixture_session();
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(host.run(idx, &snapshot, false));
    let (outcome, message) = host
        .wait_finished(Duration::from_secs(120))
        .expect("probe finished");
    assert_eq!(outcome, RunOutcome::Ok, "{message}");

    let raw = std::fs::read_to_string(&output_path).expect("read capture.jsonl");
    let mut lines = raw.lines();
    let at_load: JsonValue = serde_json::from_str(lines.next().expect("at_load")).unwrap();
    let in_macro: JsonValue = serde_json::from_str(lines.next().expect("in_macro")).unwrap();
    for record in [&at_load, &in_macro] {
        assert_eq!(record["case"].as_str(), Some("corpus"));
        assert!(record.get("error").is_none(), "{record}");
        assert_eq!(record["scripts"].as_array().unwrap().len(), count);
    }

    let all = expectations();
    for script in in_macro["scripts"].as_array().unwrap() {
        let file = script["file"].as_str().unwrap_or("");
        for r in script["runs"].as_array().into_iter().flatten() {
            let macro_name = r["macro"].as_str().unwrap_or("");
            let key = format!("{file} | {macro_name}");
            let Some(pinned) = expected_value(&all, "runs", &key) else {
                continue;
            };
            let Some(pinned_events) = pinned.get("events").and_then(JsonValue::as_array) else {
                continue;
            };
            let mut got_events = r["document"]["events"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if all["random_drawings"]
                .get(&key)
                .and_then(JsonValue::as_str)
                .is_some()
            {
                got_events = without_drawings(&got_events);
            }
            assert_eq!(
                normalize_numbers(&JsonValue::Array(got_events)),
                normalize_numbers(&JsonValue::Array(pinned_events.clone())),
                "{key}: the probe's run and the host's differ"
            );
        }
    }
}
