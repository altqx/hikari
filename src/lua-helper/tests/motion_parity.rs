#![forbid(unsafe_code)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{RunRecord, TempDir, autoload_dir, helper_path, include_dir, repo_root};
use hikari_ass::load_ass;
use hikari_automation::{
    AegisubFrameTimes, AutomationPathContext, AutomationServiceRouter, ClipboardPort,
    LuaScriptHost, MacroMediaPort, ProjectProperties, RunOutcome, ScriptHostEvent, ScriptHostState,
    VideoFrame, VideoSize, apply_macro_result, snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection};
use hikari_lua_protocol::{
    DialogRequest, DialogResult, DialogValue, DialogValueType, MacroSnapshot, dialog_value_type,
    initial_dialog_result,
};
use hikari_motion_data::{FrameTimes, MotionOptions, apply_motion, parse, revert_motion};
use hikari_subtitle::LineId;
use serde_json::{Map, Value as JsonValue, json};

const TIMEOUT: Duration = Duration::from_secs(60);

fn corpus_dir() -> PathBuf {
    repo_root().join("tests/fixtures/motion-data")
}

fn automation_stage_dir() -> PathBuf {
    repo_root().join("Automation/automation")
}

fn amo_script_path() -> PathBuf {
    autoload_dir().join("a-mo.Aegisub-Motion.moon")
}

fn read_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn canonical_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if !rest.starts_with('{') {
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }
        let Some(rel_close) = rest.find('}') else {
            out.push_str(rest);
            break;
        };
        let close = i + rel_close;
        let block = &text[i + 1..close];
        let mut tags: Vec<String> = Vec::new();
        let mut depth = 0i32;
        for c in block.chars() {
            if c == '\\' && depth == 0 {
                tags.push(String::new());
            }
            if tags.is_empty() {
                tags.push(String::new());
            }
            if let Some(last) = tags.last_mut() {
                last.push(c);
            }
            if c == '(' {
                depth += 1;
            } else if c == ')' && depth > 0 {
                depth -= 1;
            }
        }
        tags.sort();
        out.push('{');
        for t in tags {
            out.push_str(&t);
        }
        out.push('}');
        i = close + 1;
    }
    out
}

fn sorted_json(value: &JsonValue) -> JsonValue {
    match value {
        JsonValue::Array(arr) => JsonValue::Array(arr.iter().map(sorted_json).collect()),
        JsonValue::Object(obj) => {
            let mut keys: Vec<&String> = obj.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), sorted_json(&obj[k]));
            }
            JsonValue::Object(out)
        }
        other => other.clone(),
    }
}

fn normalized_stage_message(message: &str) -> String {
    let stage = automation_stage_dir().to_string_lossy().into_owned();
    let stage_fwd = stage.replace('\\', "/");
    let mut s = message.replace('\\', "/");
    if cfg!(windows) {
        let lower_s = s.to_ascii_lowercase();
        let lower_stage = stage_fwd.to_ascii_lowercase();
        let mut out = String::with_capacity(s.len());
        let mut pos = 0;
        while let Some(rel) = lower_s[pos..].find(&lower_stage) {
            let hit = pos + rel;
            out.push_str(&s[pos..hit]);
            out.push_str("<stage>");
            pos = hit + stage_fwd.len();
        }
        out.push_str(&s[pos..]);
        s = out;
    } else {
        s = s.replace(&stage_fwd, "<stage>");
    }
    s.split('\n').take(2).collect::<Vec<_>>().join("\n")
}

struct NoClipboard;

impl ClipboardPort for NoClipboard {
    fn text(&self) -> String {
        String::new()
    }

    fn set_text(&mut self, _text: &str) -> bool {
        false
    }
}

struct CorpusVideo {
    starts: Vec<i64>,
}

impl CorpusVideo {
    fn new() -> Self {
        Self {
            starts: (0..2398).map(|i| i * 1001 / 24).collect(),
        }
    }

    fn motion_frame_times(&self) -> FrameTimes {
        FrameTimes::from_frame_starts(self.starts.clone()).expect("valid motion frame times")
    }
}

impl MacroMediaPort for CorpusVideo {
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
        Some(Vec::new())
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
            video_frame_shown: 104,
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

fn extra_value(key: &str, value: &str) -> JsonValue {
    if key == "a-mo"
        && let Ok(JsonValue::Object(mut obj)) = serde_json::from_str::<JsonValue>(value)
    {
        if obj.contains_key("uuid") {
            obj.insert("uuid".to_owned(), JsonValue::String("<uuid>".to_owned()));
        }
        return JsonValue::Object(obj);
    }
    JsonValue::String(value.to_owned())
}

fn events_of_snapshot(s: &MacroSnapshot) -> JsonValue {
    let mut out = Vec::new();
    for d in &s.dialogues {
        let mut obj = Map::new();
        obj.insert("layer".to_owned(), json!(d.layer));
        obj.insert("start".to_owned(), json!(d.start_ms));
        obj.insert("end".to_owned(), json!(d.end_ms));
        obj.insert("style".to_owned(), JsonValue::String(d.style.clone()));
        obj.insert(
            "text".to_owned(),
            JsonValue::String(canonical_tags(&d.text)),
        );
        if d.comment {
            obj.insert("comment".to_owned(), JsonValue::Bool(true));
        }
        if !d.extra.is_empty() {
            let mut extra = Map::new();
            for (k, v) in &d.extra {
                extra.insert(k.clone(), extra_value(k, v));
            }
            obj.insert("extra".to_owned(), JsonValue::Object(extra));
        }
        out.push(sorted_json(&JsonValue::Object(obj)));
    }
    JsonValue::Array(out)
}

fn answer_dialog(request: &DialogRequest, entry: &JsonValue) -> DialogResult {
    let mut result = initial_dialog_result(request);
    let button = entry["button"].as_str().unwrap_or("");
    for (i, b) in request.buttons.iter().enumerate() {
        if b == button {
            result.pressed = i as i32;
        }
    }
    assert!(result.pressed >= 0, "no button {button}");
    let values = entry.get("values").and_then(JsonValue::as_object);
    for (i, ctrl) in request.controls.iter().enumerate() {
        if ctrl.name.is_empty() {
            continue;
        }
        let Some(raw) = values.and_then(|m| m.get(&ctrl.name)) else {
            continue;
        };
        let resolved;
        let v = if let Some(s) = raw.as_str()
            && let Some(rel) = s.strip_prefix('@')
        {
            resolved = JsonValue::String(read_file(&corpus_dir().join(rel)));
            &resolved
        } else {
            raw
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

fn corpus_session(name: &str) -> DocumentSession {
    let data = fs::read(corpus_dir().join(name)).expect("read corpus ass");
    DocumentSession::from_loaded(load_ass(&data))
}

fn wait_for<F: Fn() -> bool>(cond: F, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while !cond() {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

fn select_rows(session: &mut DocumentSession, rows: &JsonValue) {
    let snapshot = snapshot_for_macro(session).expect("snapshot");
    let mut selection = Selection::default();
    for row in rows.as_array().expect("rows") {
        let idx = (row.as_i64().expect("row int") - 1) as usize;
        selection
            .selected
            .insert(LineId(snapshot.dialogues[idx].id));
    }
    selection.active = selection.selected.iter().next().copied();
    session.set_selection(selection);
}

fn select_tracked(session: &mut DocumentSession) {
    let snapshot = snapshot_for_macro(session).expect("snapshot");
    let mut tracked = Selection::default();
    for d in &snapshot.dialogues {
        if d.extra.iter().any(|(k, _)| k == "a-mo") {
            tracked.selected.insert(LineId(d.id));
        }
    }
    tracked.active = tracked.selected.iter().next().copied();
    session.set_selection(tracked);
}

struct ParityHarness {
    work: TempDir,
    automation: PathBuf,
    runs: usize,
    video: CorpusVideo,
}

impl ParityHarness {
    fn new(tag: &str) -> Self {
        let work = TempDir::new(tag);
        let automation = work.join("Automation");
        Self {
            work,
            automation,
            runs: 0,
            video: CorpusVideo::new(),
        }
    }

    fn fresh_automation_folder(&mut self, name: &str) {
        self.automation = self.work.join(&format!("{name}/Automation"));
        for sub in ["log", "autosave", "temp", "config"] {
            fs::create_dir_all(self.automation.join(sub)).expect("create automation subdir");
        }
        fs::write(
            self.automation.join("config/l0.DependencyControl.json"),
            r#"{"config": {"updaterEnabled": false}}"#,
        )
        .expect("write depctrl config");
    }

    fn run_macro(
        &self,
        session: &mut DocumentSession,
        macro_name: &str,
        answers: &[JsonValue],
    ) -> JsonValue {
        let host = LuaScriptHost::new(
            helper_path(),
            amo_script_path().to_string_lossy().into_owned(),
            include_dir(),
            3,
        );
        let paths = AutomationPathContext {
            automation_dir: self.automation.to_string_lossy().into_owned(),
            dictionary_dir: self.work.join("Dictionary").to_string_lossy().into_owned(),
            windows: cfg!(windows),
            ..AutomationPathContext::default()
        };
        host.set_service_handler(Some(Arc::new(move |req, reply| {
            let mut clipboard = NoClipboard;
            let mut video = CorpusVideo::new();
            let paths_clone = paths.clone();
            let mut router = AutomationServiceRouter::new();
            router.set_clipboard(Some(&mut clipboard));
            router.set_media(Some(&mut video));
            router.set_path_context(move || paths_clone.clone());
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
        assert_eq!(
            host.wait_loaded(TIMEOUT),
            ScriptHostState::Ready,
            "script load failed: {}",
            host.last_error()
        );
        let info = host.info();
        let index = info
            .macros
            .iter()
            .position(|m| m.name == macro_name)
            .unwrap_or_else(|| panic!("no macro {macro_name}"));

        let answers_owned = answers.to_vec();
        let dialog_idx = Arc::new(Mutex::new(0usize));
        let refusals = Arc::new(Mutex::new(Vec::<String>::new()));
        let refusals_cb = Arc::clone(&refusals);
        host.set_dialog_handler(Some(Arc::new(move |request, reply| {
            let mut idx_guard = dialog_idx.lock().unwrap_or_else(|e| e.into_inner());
            let n = *idx_guard;
            *idx_guard += 1;
            drop(idx_guard);
            if n < answers_owned.len() {
                reply(answer_dialog(&request, &answers_owned[n]));
                return;
            }
            let mut ref_guard = refusals_cb.lock().unwrap_or_else(|e| e.into_inner());
            for c in &request.controls {
                if !c.label.is_empty() || !c.text.is_empty() {
                    ref_guard.push(if c.label.is_empty() {
                        c.text.clone()
                    } else {
                        c.label.clone()
                    });
                }
            }
            reply(initial_dialog_result(&request));
        })));

        let snapshot = snapshot_for_macro(session).expect("snapshot");
        session.set_read_only(true);
        assert!(host.run(index as i32, &snapshot, false), "host.run failed");
        assert!(
            wait_for(
                || rec
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .outcome
                    .is_some(),
                TIMEOUT
            ),
            "macro {macro_name} did not finish"
        );
        session.set_read_only(false);

        let (outcome, message, log) = {
            let r = rec.lock().unwrap_or_else(|e| e.into_inner());
            (r.outcome.unwrap(), r.message.clone(), r.log.clone())
        };
        let refusal_list = refusals.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ok = outcome == RunOutcome::Ok;
        let mut record = Map::new();
        record.insert(
            "outcome".to_owned(),
            JsonValue::String(if ok { "ok" } else { "stopped" }.to_owned()),
        );
        if !log.is_empty() {
            record.insert("log".to_owned(), json!(log));
        }
        if !refusal_list.is_empty() {
            record.insert(
                "refusal".to_owned(),
                JsonValue::String(refusal_list.join("\n")),
            );
        }
        if !ok && !message.is_empty() {
            record.insert(
                "message".to_owned(),
                JsonValue::String(normalized_stage_message(&message)),
            );
        }
        if ok && let Some(result) = host.last_result() {
            let steps = session.history_size();
            apply_macro_result(session, &snapshot, &result, macro_name, "motion_parity")
                .expect("apply_macro_result");
            record.insert(
                "undo_steps".to_owned(),
                json!((session.history_size() - steps) as i64),
            );
            let after = snapshot_for_macro(session).expect("after snapshot");
            let input = events_of_snapshot(&snapshot);
            let input_arr = input.as_array().unwrap();
            let after_events = events_of_snapshot(&after);
            let mut changed = Vec::new();
            let mut kept = 0i64;
            for e in after_events.as_array().unwrap() {
                if input_arr.contains(e) {
                    kept += 1;
                } else {
                    changed.push(e.clone());
                }
            }
            record.insert("unchanged".to_owned(), json!(kept));
            record.insert("events".to_owned(), JsonValue::Array(changed));
            let mut selected = Vec::new();
            for (i, d) in after.dialogues.iter().enumerate() {
                if session.selection().selected.contains(&LineId(d.id)) {
                    selected.push(json!((i + 1) as i64));
                }
            }
            record.insert("selected".to_owned(), JsonValue::Array(selected));
        }
        sorted_json(&JsonValue::Object(record))
    }

    fn run_case(&mut self, spec: &JsonValue, corpus: &JsonValue) -> JsonValue {
        self.runs += 1;
        let name = spec["name"].as_str().expect("case name");
        self.fresh_automation_folder(&format!("{name}{}", self.runs));
        let mut session = corpus_session(corpus["document"].as_str().expect("document"));
        select_rows(&mut session, &spec["selection"]);
        let dialogs = spec["dialogs"].as_array().expect("dialogs");
        let apply = self.run_macro(&mut session, "Aegisub-Motion/Apply", dialogs);
        let mut out = Map::new();
        out.insert("apply".to_owned(), apply);
        if let Some(then_obj) = spec.get("then").and_then(JsonValue::as_object)
            && !then_obj.is_empty()
        {
            select_tracked(&mut session);
            let macro_name = then_obj["macro"].as_str().expect("then.macro");
            let then_rec = self.run_macro(&mut session, macro_name, &[]);
            out.insert("then".to_owned(), then_rec);
        }
        sorted_json(&JsonValue::Object(out))
    }
}

// parity: MotionParity.AegisubMotionMatchesItsGoldens
#[test]
fn aegisub_motion_matches_its_goldens() {
    let corpus: JsonValue =
        serde_json::from_str(&read_file(&corpus_dir().join("cases.json"))).expect("cases.json");
    let cases = corpus["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    let mut harness = ParityHarness::new("motion-parity-goldens");
    for spec in cases {
        let name = spec["name"].as_str().expect("case name");
        if spec.get("unstable").is_some() {
            continue;
        }
        let expected: JsonValue = sorted_json(
            &serde_json::from_str(&read_file(
                &corpus_dir().join("amo").join(format!("{name}.json")),
            ))
            .unwrap_or_else(|e| panic!("amo/{name}.json: {e}")),
        );
        let actual = harness.run_case(spec, &corpus);
        assert_eq!(
            serde_json::to_string_pretty(&expected).unwrap(),
            serde_json::to_string_pretty(&actual).unwrap(),
            "{name}"
        );
    }
}

// parity: MotionParity.EitherRevertUndoesEitherApply
#[test]
fn either_revert_undoes_either_apply() {
    let corpus: JsonValue =
        serde_json::from_str(&read_file(&corpus_dir().join("cases.json"))).expect("cases.json");
    let track = parse(&fs::read(corpus_dir().join("main.txt")).expect("read main.txt"))
        .expect("parse main.txt");
    let mut harness = ParityHarness::new("motion-parity-revert");
    let frame_times = harness.video.motion_frame_times();
    let mut checked = 0;
    for spec in corpus["cases"].as_array().expect("cases") {
        let name = spec["name"].as_str().expect("case name");
        if name != "revert" && name != "several-lines" {
            continue;
        }
        checked += 1;
        let dialogs = spec["dialogs"].as_array().expect("dialogs");
        let mut options = MotionOptions::default();
        options.main.rotation = true;
        options.main.relative_frame = dialogs[0]
            .get("values")
            .and_then(|v| v.get("startFrame"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(5) as i32;

        let doc_name = corpus["document"].as_str().expect("document");
        let mut native = corpus_session(doc_name);
        select_rows(&mut native, &spec["selection"]);
        apply_motion(&mut native, &frame_times, &track, &options, None)
            .unwrap_or_else(|e| panic!("{name} native apply: {e:?}"));

        harness.fresh_automation_folder(&format!("{name}-apply"));
        let mut amo = corpus_session(doc_name);
        select_rows(&mut amo, &spec["selection"]);
        let amo_apply = harness.run_macro(&mut amo, "Aegisub-Motion/Apply", dialogs);
        assert_eq!(amo_apply["outcome"].as_str(), Some("ok"), "{name}");

        for (label, applied) in [("native Apply", &mut native), ("a-mo Apply", &mut amo)] {
            let mut by_native = DocumentSession::new(applied.document().clone(), false);
            select_tracked(&mut by_native);
            revert_motion(&mut by_native, None)
                .unwrap_or_else(|e| panic!("{name}, {label} native revert: {e:?}"));

            select_tracked(applied);
            harness.runs += 1;
            harness.fresh_automation_folder(&format!("{name}-revert{}", harness.runs));
            let reverted = harness.run_macro(applied, "Aegisub-Motion/Revert", &[]);
            assert_eq!(reverted["outcome"].as_str(), Some("ok"), "{name}, {label}");

            let native_events =
                events_of_snapshot(&snapshot_for_macro(&mut by_native).expect("native snapshot"));
            let amo_events =
                events_of_snapshot(&snapshot_for_macro(applied).expect("amo snapshot"));
            assert_eq!(
                serde_json::to_string_pretty(&native_events).unwrap(),
                serde_json::to_string_pretty(&amo_events).unwrap(),
                "{name}, {label}"
            );
        }
    }
    assert_eq!(checked, 2);
}
