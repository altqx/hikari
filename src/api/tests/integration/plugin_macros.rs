use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use hikari_api::{
    Api, ApiEvent, ApiHost, ApiResult, AppPlaces, AutomationHost, Caller, CommandHost,
    CommandState, DialogAnswer, DocumentHost, FileHost, KeyframesHost, LuaRun, MacroInfo,
    MacroRequest, MacroStart, MediaHost, PluginCommandInfo, PluginHost, PluginReview, PluginRun,
    PluginState, Problems, ProjectHost, ProjectList, ProjectState, RowMarks, SmallFrames,
    StatusItemChange, StatusItemSet, VcsFailure, VcsFile, VcsPort, VcsRefs, VideoFrameData,
    VideoFrameRequest, WorkspaceDocument, errors,
};
use hikari_ass::load_ass;
use hikari_automation::{BUILTIN_KARAOKE_TEMPLATER, script_file_name};
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_hotkeys::hotkey_actions;
use hikari_subtitle::LineId;
use serde_json::{Map, Value, json};

const SAMPLE_ASS: &str = "\
[Script Info]
Title: Features

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello world
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Second line
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Captain speaks
";

struct FakeDocs {
    sessions: BTreeMap<DocumentId, DocumentSession>,
    target: DocumentId,
}

impl FakeDocs {
    fn new() -> Self {
        let mut sessions = BTreeMap::new();
        let doc1 = SubtitleDocument::new(load_ass(SAMPLE_ASS.as_bytes()).document);
        let doc2 = SubtitleDocument::new(load_ass(SAMPLE_ASS.as_bytes()).document);
        sessions.insert(DocumentId(1), DocumentSession::new(doc1, false));
        sessions.insert(DocumentId(2), DocumentSession::new(doc2, false));
        Self {
            sessions,
            target: DocumentId(1),
        }
    }

    fn target_session(&self) -> &DocumentSession {
        self.sessions.get(&self.target).unwrap()
    }
}

impl DocumentHost for FakeDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.sessions
            .keys()
            .map(|&id| WorkspaceDocument {
                id,
                title: format!("doc-{}.ass", id.0),
                path: None,
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(self.target)
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(s) = self.sessions.get_mut(&document) else {
            return false;
        };
        s.set_selection(selection);
        true
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct FakeCommands {
    states: BTreeMap<String, CommandState>,
    ran: Vec<String>,
}

impl Default for FakeCommands {
    fn default() -> Self {
        let mut states = BTreeMap::new();
        states.insert(
            "GLOBAL_SAVE_SUBS".to_owned(),
            CommandState {
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Ctrl+S".to_owned()],
            },
        );
        states.insert(
            "GLOBAL_UNDO".to_owned(),
            CommandState {
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Ctrl+Z".to_owned()],
            },
        );
        states.insert(
            "VIDEO_PLAY".to_owned(),
            CommandState {
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Space".to_owned()],
            },
        );
        Self {
            states,
            ran: Vec::new(),
        }
    }
}

impl CommandHost for FakeCommands {
    fn state(&self, command: &str) -> Option<CommandState> {
        self.states.get(command).cloned()
    }

    fn run(&mut self, command: &str) -> bool {
        self.ran.push(command.to_owned());
        true
    }
}

struct FakeAutomation {
    list: Vec<MacroInfo>,
    requests: Vec<MacroRequest>,
    next_run: Result<LuaRun, MacroStart>,
}

impl Default for FakeAutomation {
    fn default() -> Self {
        Self {
            list: vec![
                MacroInfo {
                    script: "Fade".to_owned(),
                    file: "fade.lua".to_owned(),
                    macro_name: "Fade".to_owned(),
                    ordinal: 0,
                    description: "Adds fade tags".to_owned(),
                    enabled: true,
                    disabled_reason: String::new(),
                    keys: Vec::new(),
                },
                MacroInfo {
                    script: "Fade".to_owned(),
                    file: "fade.lua".to_owned(),
                    macro_name: "Shift Fade".to_owned(),
                    ordinal: 1,
                    description: "Shifts fades".to_owned(),
                    enabled: false,
                    disabled_reason: "Not shown here.".to_owned(),
                    keys: Vec::new(),
                },
                MacroInfo {
                    script: "Clean".to_owned(),
                    file: "clean.lua".to_owned(),
                    macro_name: "Clean tags".to_owned(),
                    ordinal: 0,
                    description: "Removes empty tags".to_owned(),
                    enabled: true,
                    disabled_reason: String::new(),
                    keys: Vec::new(),
                },
            ],
            requests: Vec::new(),
            next_run: Ok(LuaRun {
                outcome: "applied".to_owned(),
                message: String::new(),
                log: String::new(),
                file: "fade.lua".to_owned(),
                document: Some(DocumentId(1)),
                dialogs: Vec::new(),
            }),
        }
    }
}

impl AutomationHost for FakeAutomation {
    fn macros(&self) -> Vec<MacroInfo> {
        self.list.clone()
    }

    fn run_macro(&mut self, request: MacroRequest) -> Result<LuaRun, MacroStart> {
        self.requests.push(request);
        self.next_run.clone()
    }
}

struct FakePlugins {
    installed: Vec<PluginState>,
    runs: Vec<String>,
    vias: Vec<String>,
    next_run: PluginRun,
    status_changes: Vec<StatusItemChange>,
    status_items: HashMap<String, Vec<String>>,
}

impl Default for FakePlugins {
    fn default() -> Self {
        let mut status_items = HashMap::new();
        status_items.insert(
            "org.example.word-count".to_owned(),
            vec!["words".to_owned()],
        );
        Self {
            installed: vec![PluginState {
                id: "org.example.word-count".to_owned(),
                name: "Word count".to_owned(),
                version: "1.0.0".to_owned(),
                source: "file".to_owned(),
                enabled: true,
                commands: vec![PluginCommandInfo {
                    id: "count".to_owned(),
                    title: "Count words".to_owned(),
                    enabled: true,
                    disabled_reason: String::new(),
                    keys: Vec::new(),
                }],
                ..Default::default()
            }],
            runs: Vec::new(),
            vias: Vec::new(),
            next_run: PluginRun::Ran,
            status_changes: Vec::new(),
            status_items,
        }
    }
}

impl PluginHost for FakePlugins {
    fn plugins(&self) -> Vec<PluginState> {
        self.installed.clone()
    }

    fn manifest(&self, _plugin: &str) -> Option<String> {
        None
    }

    fn run(&mut self, plugin: &str, command: &str, via: &str) -> PluginRun {
        self.runs.push(format!("{plugin}/{command}"));
        self.vias.push(via.to_owned());
        self.next_run
    }

    fn set_status_item(&mut self, plugin: &str, change: &StatusItemChange) -> StatusItemSet {
        let Some(items) = self.status_items.get(plugin) else {
            return StatusItemSet::NotRunning;
        };
        if !items.iter().any(|id| id == &change.id) {
            return StatusItemSet::UnknownItem;
        }
        self.status_changes.push(change.clone());
        StatusItemSet::Set
    }

    fn review(&mut self, _package: &str) -> Result<PluginReview, String> {
        Err("unsupported".to_owned())
    }

    fn install(&mut self, _package: &str, _digest: &str) -> Result<PluginReview, String> {
        Err("unsupported".to_owned())
    }
}

struct FakeMedia {
    video_open: bool,
    width: u32,
    height: u32,
    frames: u64,
    offer_small_frames: bool,
    small_frames_fail: bool,
    small_asked: Vec<VideoFrameRequest>,
    last_with_subtitles: bool,
}

impl Default for FakeMedia {
    fn default() -> Self {
        Self {
            video_open: true,
            width: 64,
            height: 36,
            frames: 100,
            offer_small_frames: false,
            small_frames_fail: false,
            small_asked: Vec::new(),
            last_with_subtitles: false,
        }
    }
}

impl FakeMedia {
    fn synthetic_bgra(frame: u64, w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                buf[off] = (x & 0xff) as u8;
                buf[off + 1] = (y & 0xff) as u8;
                buf[off + 2] = (frame & 0xff) as u8;
                buf[off + 3] = 0xff;
            }
        }
        buf
    }
}

impl MediaHost for FakeMedia {
    fn video_open(&self) -> bool {
        self.video_open
    }

    fn video_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<VideoFrameData> {
        self.last_with_subtitles = with_subtitles;
        (frame < self.frames).then(|| VideoFrameData {
            width: self.width,
            height: self.height,
            bgra: Self::synthetic_bgra(frame, self.width, self.height),
        })
    }

    fn small_frames(
        &mut self,
        request: VideoFrameRequest,
        with_subtitles: bool,
    ) -> Option<Result<SmallFrames, u64>> {
        if !self.offer_small_frames {
            return None;
        }
        self.last_with_subtitles = with_subtitles;
        self.small_asked.push(request);
        if self.small_frames_fail {
            return Some(Err(request.from));
        }
        Some(Ok(SmallFrames {
            width: 3,
            height: 2,
            pixels: request.frames().map(|frame| vec![frame as u8; 6]).collect(),
        }))
    }
}

#[derive(Default)]
struct FakeKeyframes {
    set: Vec<i64>,
    written: Option<String>,
    problem: Option<String>,
}

impl KeyframesHost for FakeKeyframes {
    fn set_keyframes(&mut self, frames: &[i64], file: Option<&str>) -> Result<(), String> {
        if let Some(p) = &self.problem {
            return Err(p.clone());
        }
        self.set = frames.to_vec();
        self.written = file.map(str::to_owned);
        Ok(())
    }
}

struct OneFile(&'static str);

impl FileHost for OneFile {
    fn read(&self, path: &str, _at_most: usize) -> Option<Vec<u8>> {
        (path == self.0).then(|| b"1".to_vec())
    }
    fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn app_places(&self) -> AppPlaces {
        AppPlaces::default()
    }
}

struct Fixture {
    files: OneFile,
    api: Api,
    docs: FakeDocs,
    commands: FakeCommands,
    automation: FakeAutomation,
    plugins: FakePlugins,
    media: FakeMedia,
    keyframes: FakeKeyframes,
    problems: Problems,
    marks: RowMarks,
}

impl Fixture {
    fn new() -> Self {
        Self {
            files: OneFile("/kf/there.txt"),
            api: Api::new(),
            docs: FakeDocs::new(),
            commands: FakeCommands::default(),
            automation: FakeAutomation::default(),
            plugins: FakePlugins::default(),
            media: FakeMedia::default(),
            keyframes: FakeKeyframes::default(),
            problems: Problems::new(),
            marks: RowMarks::new(),
        }
    }

    fn call(&mut self, caller: &Caller, op: &str, params: Value) -> ApiResult {
        let mut host = ApiHost {
            files: Some(&mut self.files),
            documents: Some(&mut self.docs),
            commands: Some(&mut self.commands),
            automation: Some(&mut self.automation),
            plugins: Some(&mut self.plugins),
            media: Some(&mut self.media),
            keyframes: Some(&mut self.keyframes),
            problems: Some(&mut self.problems),
            marks: Some(&mut self.marks),
            ..Default::default()
        };
        self.api.call(&mut host, caller, op, &params)
    }
}

fn chains() -> Caller {
    Caller {
        id: "plugin:example.chains".to_owned(),
        label: "Chains".to_owned(),
        ..Default::default()
    }
}

fn ai_caller() -> Caller {
    Caller {
        id: "ai:agent".to_owned(),
        label: "Hikari AI".to_owned(),
        reviewed: true,
        ..Default::default()
    }
}

fn err_code(res: &ApiResult) -> &str {
    match res {
        Ok(_) => "",
        Err(e) => e.code.as_str(),
    }
}

fn err_reason(res: &ApiResult) -> &str {
    match res {
        Ok(_) => "",
        Err(e) => e.data.get("reason").and_then(Value::as_str).unwrap_or(""),
    }
}

#[test]
fn macros_lists_loaded_macros_and_filters_by_query() {
    let mut f = Fixture::new();
    let all = f.call(&chains(), "automation.macros", json!({})).unwrap();
    assert_eq!(all["macros"].as_array().unwrap().len(), 3);

    let shift = f
        .call(
            &ai_caller(),
            "automation.macros",
            json!({ "query": "SHIFT" }),
        )
        .unwrap();
    let arr = shift["macros"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["file"], "fade.lua");
    assert_eq!(arr[0]["ordinal"], 1);
    assert_eq!(arr[0]["enabled"], false);
    assert_eq!(arr[0]["disabledReason"], "Not shown here.");
}

#[test]
fn run_macro_is_for_plugins_only() {
    let mut f = Fixture::new();
    let mcp = Caller {
        id: "mcp:c".to_owned(),
        label: "C".to_owned(),
        ..Default::default()
    };
    for caller in [ai_caller(), mcp] {
        let res = f.call(
            &caller,
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" }),
        );
        assert_eq!(err_code(&res), errors::NOT_GRANTED);
    }
    assert!(f.automation.requests.is_empty());
}

#[test]
fn only_a_plugin_with_vcs_write_runs_a_command_that_changes_the_repository() {
    const VIEW_ONLY: [&str; 8] = [
        "source_control.compare_rows_with",
        "source_control.line_history",
        "source_control.open_review_thread",
        "source_control.next_change",
        "source_control.open_changes",
        "source_control.previous_change",
        "source_control.show",
        "source_control.show_pull_requests",
    ];
    const NEVER_RUN: [&str; 4] = [
        "source_control.amend",
        "source_control.commit_and_push",
        "source_control.push",
        "source_control.stash",
    ];

    let source_control: Vec<&str> = hotkey_actions()
        .iter()
        .map(|action| action.symbol)
        .filter(|name| name.starts_with("source_control."))
        .collect();
    assert!(source_control.len() > 5);
    let mut f = Fixture::new();
    for name in &source_control {
        let state = CommandState {
            enabled: *name != "source_control.stash",
            disabled_reason: String::new(),
            keys: Vec::new(),
        };
        f.commands.states.insert((*name).to_owned(), state);
    }
    let without = chains();
    let with = Caller {
        vcs_write: true,
        ..chains()
    };
    for name in source_control {
        let params = json!({ "command": name });
        let refused = f.call(&without, "commands.run", params.clone());
        if VIEW_ONLY.contains(&name) {
            assert_eq!(refused.unwrap()["ran"], json!(true));
            continue;
        }
        assert_eq!(err_code(&refused), errors::NOT_GRANTED, "{name}");
        let ran = f.call(&with, "commands.run", params).is_ok();
        assert_eq!(ran, !NEVER_RUN.contains(&name), "{name}");
    }
    assert!(
        !f.commands
            .ran
            .iter()
            .any(|name| NEVER_RUN.contains(&name.as_str()))
    );
}

#[test]
fn no_caller_runs_the_templater_on_lua_the_user_has_not_trusted() {
    let mut f = Fixture::new();
    let file = script_file_name(BUILTIN_KARAOKE_TEMPLATER);
    f.automation.list = vec![MacroInfo {
        file: file.to_owned(),
        enabled: true,
        ..f.automation.list[0].clone()
    }];
    let command = format!("macro:{file}:0");
    let calls = [
        (
            "automation.run_macro",
            json!({ "file": file, "macro": "Apply karaoke template" }),
        ),
        ("commands.run", json!({ "command": command })),
    ];
    for (operation, params) in calls.clone() {
        f.call(&chains(), operation, params).unwrap();
    }
    assert_eq!(f.automation.requests.len(), 2);

    let with_code =
        format!("{SAMPLE_ASS}Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1\n");
    f.docs.sessions.insert(
        DocumentId(1),
        DocumentSession::from_loaded(load_ass(with_code.as_bytes())),
    );
    for (operation, params) in calls {
        let res = f.call(&chains(), operation, params);
        assert_eq!(err_code(&res), errors::REFUSED, "{operation}");
        assert_eq!(err_reason(&res), "lua_not_trusted", "{operation}");
    }
    assert_eq!(f.automation.requests.len(), 2);
}

#[test]
fn run_macro_passes_answers_and_returns_outcome() {
    let mut f = Fixture::new();
    f.automation.next_run = Ok(LuaRun {
        outcome: "applied".to_owned(),
        message: String::new(),
        log: "3 lines".to_owned(),
        file: "fade.lua".to_owned(),
        document: Some(DocumentId(1)),
        dialogs: Vec::new(),
    });
    let res = f
        .call(
            &chains(),
            "automation.run_macro",
            json!({
                "file": "fade.lua",
                "macro": "Fade",
                "show": "prefilled",
                "answers": [{
                    "key": "0123456789abcdef",
                    "values": { "n": 3, "name": "x", "on": true, "f": 0.5 },
                    "button": "OK"
                }]
            }),
        )
        .unwrap();
    assert_eq!(res["outcome"], "applied");
    assert_eq!(res["log"], "3 lines");
    assert_eq!(res["dialogs"], json!([]));
    assert_eq!(f.automation.requests.len(), 1);
    let req = &f.automation.requests[0];
    assert_eq!(req.file, "fade.lua");
    assert_eq!(req.macro_name, "Fade");
    assert!(req.show_answered);
    assert_eq!(req.answers.len(), 1);
    assert_eq!(req.answers[0].key, "0123456789abcdef");
    assert_eq!(req.answers[0].button, "OK");
    assert_eq!(req.answers[0].values["n"], 3);
    assert_eq!(req.answers[0].values["name"], "x");
    assert_eq!(req.answers[0].values["on"], true);
    assert_eq!(req.answers[0].values["f"], 0.5);
}

#[test]
fn run_macro_rejects_bad_dialog_key() {
    let mut f = Fixture::new();
    let res = f.call(
        &chains(),
        "automation.run_macro",
        json!({
            "file": "fade.lua",
            "macro": "Fade",
            "answers": [{ "key": "not-a-key", "values": {} }]
        }),
    );
    assert_eq!(err_code(&res), errors::INVALID_PARAMS);
}

#[test]
fn run_macro_reports_start_failures() {
    let mut f = Fixture::new();
    f.automation.next_run = Err(MacroStart::Busy);
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" })
        )),
        errors::BUSY
    );

    f.automation.next_run = Err(MacroStart::NotFound);
    let unknown = f
        .call(
            &chains(),
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" }),
        )
        .unwrap_err();
    assert_eq!(unknown.code, errors::NOT_FOUND);
    assert_eq!(unknown.message, "No loaded macro \"Fade\" in fade.lua.");
    assert_eq!(unknown.data, json!({ "file": "fade.lua", "macro": "Fade" }));

    for (start, why) in [
        (MacroStart::NoDocument, "no_document"),
        (MacroStart::Ambiguous, "ambiguous"),
        (MacroStart::Disabled, "disabled"),
        (MacroStart::NotApproved, "not_approved"),
    ] {
        f.automation.next_run = Err(start);
        let res = f.call(
            &chains(),
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" }),
        );
        assert_eq!(err_code(&res), errors::REFUSED);
        assert_eq!(err_reason(&res), why);
    }
}

#[test]
fn macro_runs_on_selection_set_just_before() {
    let mut f = Fixture::new();
    f.call(&chains(), "selection.set", json!({ "selected": [2] }))
        .unwrap();
    assert_eq!(
        f.docs.target_session().selection().selected,
        BTreeSet::from([LineId(2)])
    );
    f.call(
        &chains(),
        "automation.run_macro",
        json!({ "file": "fade.lua", "macro": "Fade" }),
    )
    .unwrap();
    f.call(&chains(), "selection.set", json!({ "selected": [1, 3] }))
        .unwrap();
    assert_eq!(
        f.docs.target_session().selection().selected,
        BTreeSet::from([LineId(1), LineId(3)])
    );
}

#[test]
fn macro_ran_event_delivers_outcome_and_answers() {
    let mut f = Fixture::new();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let heard_cb = Arc::clone(&heard);
    f.api.subscribe(
        &chains(),
        vec!["macro.ran".to_owned()],
        Box::new(move |ev: &ApiEvent| {
            heard_cb.lock().unwrap().push(ev.data().clone());
        }),
    );

    let mut values = Map::new();
    values.insert("n".to_owned(), json!(3));
    values.insert("name".to_owned(), json!("x"));
    let dialogs = vec![DialogAnswer {
        key: "0123456789abcdef".to_owned(),
        values,
        button: "OK".to_owned(),
        controls: Vec::new(),
    }];
    let host = ApiHost {
        documents: Some(&mut f.docs),
        ..Default::default()
    };
    f.api.macro_ran(
        &host,
        DocumentId(1),
        "fade.lua",
        "Fade",
        "applied",
        &dialogs,
    );

    let events = heard.lock().unwrap();
    assert_eq!(events.len(), 1);
    let data = &events[0];
    assert_eq!(data["document"], 1);
    assert_eq!(data["file"], "fade.lua");
    assert_eq!(data["macro"], "Fade");
    assert_eq!(data["outcome"], "applied");
    assert_eq!(data["ok"], true);
    let d = &data["dialogs"][0];
    assert_eq!(d["key"], "0123456789abcdef");
    assert_eq!(d["values"]["n"], 3);
    assert_eq!(d["values"]["name"], "x");
    assert_eq!(d["button"], "OK");
}

#[test]
fn run_macro_accepts_controls_without_key() {
    let mut f = Fixture::new();
    let res = f
        .call(
            &chains(),
            "automation.run_macro",
            json!({
                "file": "fade.lua",
                "macro": "Fade",
                "answers": [{
                    "controls": [{ "name": "n", "kind": "intedit" }],
                    "values": { "n": 4 },
                    "button": "OK"
                }]
            }),
        )
        .unwrap();
    assert_eq!(res["outcome"], "applied");
    assert_eq!(f.automation.requests[0].answers[0].key, "");
    assert_eq!(f.automation.requests[0].answers[0].controls.len(), 1);
    assert_eq!(f.automation.requests[0].answers[0].controls[0].name, "n");
}

#[test]
fn frames_rejects_overflow_and_truncating_bounds() {
    let mut f = Fixture::new();
    let overflow_range = f.call(
        &chains(),
        "video.frames",
        json!({ "from": 0, "to": u64::MAX, "stride": 1 }),
    );
    let refused = overflow_range.unwrap_err();
    assert_eq!(refused.code, errors::INVALID_PARAMS);
    assert_eq!(refused.data, json!({ "pointer": "/to" }));

    let truncating_edge = f.call(
        &chains(),
        "video.frames",
        json!({ "from": 0, "to": 0, "maxEdge": u64::from(u32::MAX) + 64 }),
    );
    assert_eq!(err_code(&truncating_edge), errors::INVALID_PARAMS);

    let max_stride = f.call(
        &chains(),
        "video.frames",
        json!({ "from": 0, "to": 0, "stride": u64::MAX }),
    );
    assert!(max_stride.is_ok());
}

fn other_plugin() -> Caller {
    Caller {
        id: "plugin:example.other".to_owned(),
        label: "Other".to_owned(),
        ..Default::default()
    }
}

#[test]
fn marks_belong_to_the_calling_plugin_and_to_one_document() {
    let mut f = Fixture::new();
    let mark =
        |line: u64, colour: &str| json!({ "line": line, "colour": colour, "tooltip": "Changed" });
    let set = f.call(
        &chains(),
        "marks.set",
        json!({ "marks": [mark(1, "warning"), mark(3, "danger")] }),
    );
    assert_eq!(set.unwrap(), json!({ "document": 1, "marked": 2 }));
    f.call(
        &other_plugin(),
        "marks.set",
        json!({ "marks": [mark(1, "accent")] }),
    )
    .unwrap();

    f.call(&chains(), "marks.clear", json!({ "lines": [1] }))
        .unwrap();
    let list = f.call(&chains(), "marks.list", json!({})).unwrap();
    assert_eq!(list["marks"], json!([mark(3, "danger")]));
    let owners = |f: &Fixture, document| -> Vec<String> {
        f.marks
            .shown(DocumentId(document))
            .map(|shown| shown.owner.to_owned())
            .collect()
    };
    assert_eq!(
        owners(&f, 1),
        ["plugin:example.chains", "plugin:example.other"]
    );
    assert!(owners(&f, 2).is_empty());

    let refused = f.call(&ai_caller(), "marks.list", json!({})).unwrap_err();
    assert_eq!(refused.message, "Only plugins mark Grid rows.");
    let gone = f
        .call(
            &chains(),
            "marks.set",
            json!({ "marks": [mark(99, "accent")] }),
        )
        .unwrap_err();
    assert_eq!(gone.data, json!({ "line": 99, "pointer": "/marks/0" }));
}

#[test]
fn problems_list_in_document_order_and_a_quick_fix_is_one_undo_step() {
    let mut f = Fixture::new();
    let revision = f.docs.target_session().revision();
    f.call(
        &chains(),
        "problems.set",
        json!({ "revision": revision, "problems": [
            { "line": 3, "from": 0, "to": 7, "severity": "warning", "message": "Second" },
            { "line": 1, "from": 6, "to": 11, "severity": "error", "message": "First",
              "fixes": [{ "title": "Use here", "edits": [{ "from": 6, "to": 11, "insert": "here" }] }] },
        ]}),
    )
    .unwrap();
    f.call(
        &other_plugin(),
        "problems.set",
        json!({ "revision": revision, "set": "style", "problems": [
            { "line": 1, "severity": "hint", "message": "Other" },
        ]}),
    )
    .unwrap();

    let messages = |f: &mut Fixture, params: Value| -> Vec<Value> {
        let list = f.call(&ai_caller(), "problems.list", params).unwrap();
        list["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|problem| problem["message"].clone())
            .collect()
    };
    assert_eq!(messages(&mut f, json!({})), ["Other", "First", "Second"]);
    assert_eq!(
        messages(&mut f, json!({ "severity": "warning" })),
        ["First", "Second"]
    );
    assert_eq!(
        messages(&mut f, json!({ "source": "example.other" })),
        ["Other"]
    );

    let list = f.call(&ai_caller(), "problems.list", json!({})).unwrap();
    let id = list["problems"][1]["id"].clone();
    let steps = f.docs.target_session().history_size();
    f.call(
        &ai_caller(),
        "problems.fix",
        json!({ "problem": id, "fix": 0 }),
    )
    .unwrap();
    let session = f.docs.target_session();
    assert_eq!(
        session.document().line(LineId(1)).unwrap().text,
        b"Hello here"
    );
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Chains: Use here"
    );
    assert_eq!(messages(&mut f, json!({})), ["Second"]);

    let gone = f.call(
        &ai_caller(),
        "problems.fix",
        json!({ "problem": id, "fix": 0 }),
    );
    assert_eq!(err_code(&gone), errors::STALE_REVISION);
}

#[test]
fn set_keyframes_sorts_them_and_writes_only_a_granted_writable_file() {
    let mut f = Fixture::new();
    let plain = f
        .call(
            &chains(),
            "video.set_keyframes",
            json!({ "frames": [30, 0, 12, 30] }),
        )
        .unwrap();
    assert_eq!(plain, json!({ "count": 3 }));
    assert_eq!(f.keyframes.set, [0, 12, 30]);
    assert_eq!(f.keyframes.written, None);

    let writable = f.api.grant_file(&chains().id, "/kf/ep01.txt", true);
    let read_only = f.api.grant_file(&chains().id, "/kf/old.txt", false);
    let into = |file: &str| json!({ "frames": [5], "file": file });
    let written = f
        .call(&chains(), "video.set_keyframes", into(&writable))
        .unwrap();
    assert_eq!(written, json!({ "count": 1, "file": writable }));
    assert_eq!(f.keyframes.written.as_deref(), Some("/kf/ep01.txt"));

    let refused = f
        .call(&chains(), "video.set_keyframes", into(&read_only))
        .unwrap_err();
    assert_eq!(refused.code, errors::READ_ONLY);
    assert_eq!(refused.data, json!({ "file": read_only }));
    let ungranted = f.call(&chains(), "video.set_keyframes", into("/kf/ep01.txt"));
    assert_eq!(err_code(&ungranted), errors::NOT_GRANTED);
    assert_eq!(f.keyframes.set, [5]);

    for (caller, path, reason) in [
        (chains(), "/show/.hikari/project.toml", "user_only"),
        (ai_caller(), "/show/.hikari/project.toml", "user_only"),
        (ai_caller(), "/kf/there.txt", "not_reviewed"),
        (chains(), "/kf/there.txt", ""),
        (ai_caller(), "/kf/new.txt", ""),
    ] {
        f.keyframes.written = None;
        let file = f.api.grant_file(&caller.id, path, true);
        let answer = f.call(&caller, "video.set_keyframes", into(&file));
        assert_eq!(err_reason(&answer), reason, "{path}");
        let written = f.keyframes.written.as_deref();
        assert_eq!(written, reason.is_empty().then_some(path));
    }
}

/// Two main windows: document 2 is in the second one, and the first was used last.
struct TwoWindows;

impl ProjectHost for TwoWindows {
    fn project(&self) -> Option<ProjectState> {
        self.project_of(DocumentId(1))
    }

    fn project_of(&self, document: DocumentId) -> Option<ProjectState> {
        Some(ProjectState {
            root: format!("/project-{}", document.0),
            ..ProjectState::default()
        })
    }

    fn kept_from_ai(&self, _: &Path) -> ProjectList {
        ProjectList::NoProject
    }

    fn unreadable_settings(&self, _: &Path) -> String {
        String::new()
    }
}

struct EchoGit;

impl VcsPort for EchoGit {
    fn refs(&self, at: &str, _: usize) -> Result<VcsRefs, VcsFailure> {
        Ok(VcsRefs {
            root: at.to_owned(),
            ..VcsRefs::default()
        })
    }

    fn show(&self, _: &str, _: &str) -> Result<VcsFile, VcsFailure> {
        unreachable!("only refs is asked")
    }
}

#[test]
fn git_reads_the_project_of_the_window_an_unsaved_document_is_in() {
    let mut docs = FakeDocs::new();
    let mut host = ApiHost {
        documents: Some(&mut docs),
        project: Some(&TwoWindows),
        vcs: Some(&EchoGit),
        ..ApiHost::default()
    };
    let caller = Caller {
        id: "plugin:git".to_owned(),
        vcs_read: true,
        all_documents: true,
        ..Caller::default()
    };
    for (params, root) in [
        (json!({}), "/project-1"),
        (json!({ "document": 2 }), "/project-2"),
    ] {
        let refs = Api::new().call(&mut host, &caller, "vcs.refs", &params);
        assert_eq!(refs.unwrap()["root"], root);
    }
}
