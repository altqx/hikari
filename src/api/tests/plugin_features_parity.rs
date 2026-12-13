use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use hikari_api::{
    Api, ApiEvent, ApiHost, ApiResult, AutomationHost, Caller, CommandHost, CommandState,
    DialogAnswer, DialogControlInfo, DocumentHost, KeyframesHost, LuaRun, MacroInfo, MacroRequest,
    MacroStart, MediaHost, PluginCommandInfo, PluginFile, PluginHost, PluginReview, PluginRun,
    PluginState, ProblemStore, ScaffoldedPlugin, StatusItemChange, StatusItemSet, VideoFrameData,
    VideoFrameRequest, WorkspaceDocument, errors,
};
use hikari_ass::load_ass;
use hikari_base64::decode as b64_decode;
use hikari_document::{Command, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::RowMarksStore;
use hikari_subtitle::{LineId, SharedLine};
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

    fn target_session_mut(&mut self) -> &mut DocumentSession {
        self.sessions.get_mut(&self.target).unwrap()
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
                name: "Save Subtitles".to_owned(),
                window: "global".to_owned(),
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Ctrl+S".to_owned()],
            },
        );
        states.insert(
            "GLOBAL_UNDO".to_owned(),
            CommandState {
                name: "Undo".to_owned(),
                window: "global".to_owned(),
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Ctrl+Z".to_owned()],
            },
        );
        states.insert(
            "VIDEO_PLAY".to_owned(),
            CommandState {
                name: "Play Video".to_owned(),
                window: "video".to_owned(),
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
    fn list_commands(&self) -> Vec<String> {
        self.states.keys().cloned().collect()
    }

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
            "plugin:org.example.word-count".to_owned(),
            vec!["words".to_owned()],
        );
        Self {
            installed: vec![PluginState {
                id: "org.example.word-count".to_owned(),
                name: "Word count".to_owned(),
                version: "1.0.0".to_owned(),
                tier: "restricted".to_owned(),
                enabled: true,
                running: true,
                commands: vec![PluginCommandInfo {
                    id: "count".to_owned(),
                    title: "Count words".to_owned(),
                    enabled: true,
                    disabled_reason: String::new(),
                    keys: Vec::new(),
                }],
            }],
            runs: Vec::new(),
            vias: Vec::new(),
            next_run: PluginRun {
                ok: true,
                reason: None,
                message: String::new(),
            },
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
        self.next_run.clone()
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

    fn scaffold(
        &mut self,
        _plugin: &str,
        _files: &[PluginFile],
    ) -> Result<ScaffoldedPlugin, String> {
        Err("unsupported".to_owned())
    }

    fn scaffolded_package(&self, _plugin: &str) -> Option<String> {
        None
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

    fn frame_count(&self) -> u64 {
        self.frames
    }

    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<Vec<u8>> {
        self.last_with_subtitles = with_subtitles;
        if frame >= self.frames {
            return None;
        }
        Some(Self::synthetic_bgra(frame, self.width, self.height))
    }

    fn small_frames(&mut self, req: VideoFrameRequest) -> Option<Vec<VideoFrameData>> {
        if !self.offer_small_frames {
            return None;
        }
        self.small_asked.push(req);
        if self.small_frames_fail {
            return None;
        }
        let mut out = Vec::new();
        let mut idx = req.from;
        while idx <= req.to {
            let full = Self::synthetic_bgra(idx, self.width, self.height);
            let mut bytes = Vec::with_capacity(
                (req.width as usize) * (req.height as usize) * if req.luma { 1 } else { 4 },
            );
            for y in 0..req.height {
                let sy = ((u64::from(y) * u64::from(self.height)) / u64::from(req.height)) as usize;
                for x in 0..req.width {
                    let sx =
                        ((u64::from(x) * u64::from(self.width)) / u64::from(req.width)) as usize;
                    let off = (sy * (self.width as usize) + sx) * 4;
                    let b = full[off];
                    let g = full[off + 1];
                    let r = full[off + 2];
                    let a = full[off + 3];
                    if req.luma {
                        let luma = ((77u32 * u32::from(r)
                            + 150u32 * u32::from(g)
                            + 29u32 * u32::from(b)
                            + 128)
                            >> 8) as u8;
                        bytes.push(luma);
                    } else {
                        bytes.extend_from_slice(&[b, g, r, a]);
                    }
                }
            }
            out.push(VideoFrameData { frame: idx, bytes });
            match idx.checked_add(req.stride) {
                Some(next) => idx = next,
                None => break,
            }
        }
        Some(out)
    }
}

#[derive(Default)]
struct FakeKeyframes {
    set: Vec<i64>,
    written: Option<String>,
    problem: Option<String>,
}

impl KeyframesHost for FakeKeyframes {
    fn set_keyframes(&mut self, frames: &[i64]) -> Result<(), String> {
        if let Some(p) = &self.problem {
            return Err(p.clone());
        }
        self.set = frames.to_vec();
        Ok(())
    }

    fn write_keyframes(&mut self, path: &str, _frames: &[i64]) -> Result<(), String> {
        if let Some(p) = &self.problem {
            return Err(p.clone());
        }
        self.written = Some(path.to_owned());
        Ok(())
    }
}

struct Fixture {
    api: Api,
    docs: FakeDocs,
    commands: FakeCommands,
    automation: FakeAutomation,
    plugins: FakePlugins,
    media: FakeMedia,
    keyframes: FakeKeyframes,
    problems: ProblemStore,
    marks: RowMarksStore,
}

impl Fixture {
    fn new() -> Self {
        Self {
            api: Api::new(),
            docs: FakeDocs::new(),
            commands: FakeCommands::default(),
            automation: FakeAutomation::default(),
            plugins: FakePlugins::default(),
            media: FakeMedia::default(),
            keyframes: FakeKeyframes::default(),
            problems: ProblemStore::new(),
            marks: RowMarksStore::new(),
        }
    }

    fn call(&mut self, caller: &Caller, op: &str, params: Value) -> ApiResult {
        let mut host = ApiHost {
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

fn other() -> Caller {
    Caller {
        id: "plugin:example.other".to_owned(),
        label: "Other".to_owned(),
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

fn set_text_params(session: &DocumentSession, line: u64, text: &str) -> Value {
    json!({
        "revision": session.revision(),
        "name": "Step",
        "edits": [{ "op": "set_line", "line": line, "fields": { "text": text } }]
    })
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

// parity: PluginFeatures.MacrosListsTheLoadedMacrosAndFiltersByQuery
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

// parity: PluginFeatures.RunMacroIsForPluginsOnly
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

// parity: PluginFeatures.RunMacroPassesTheAnswersAndAnswersWithTheOutcomeWhenTheMacroEnds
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

// parity: PluginFeatures.RunMacroAnswersWithTheDialogsItsRunGotAsMacroRanGivesThem
#[test]
fn run_macro_answers_with_dialogs() {
    let mut f = Fixture::new();
    let mut values = Map::new();
    values.insert("n".to_owned(), json!(3));
    f.automation.next_run = Ok(LuaRun {
        outcome: "applied".to_owned(),
        message: String::new(),
        log: String::new(),
        file: "fade.lua".to_owned(),
        document: Some(DocumentId(1)),
        dialogs: vec![DialogAnswer {
            key: "0123456789abcdef".to_owned(),
            values,
            button: "OK".to_owned(),
            controls: vec![DialogControlInfo {
                name: "n".to_owned(),
                kind: "intedit".to_owned(),
                label: "Times".to_owned(),
                min: Some(1.0),
                max: Some(9.0),
                ..Default::default()
            }],
        }],
    });
    let res = f
        .call(
            &chains(),
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" }),
        )
        .unwrap();
    let dialogs = res["dialogs"].as_array().unwrap();
    assert_eq!(dialogs.len(), 1);
    assert_eq!(dialogs[0]["key"], "0123456789abcdef");
    assert_eq!(dialogs[0]["values"]["n"], 3);
    assert_eq!(dialogs[0]["button"], "OK");
    assert_eq!(dialogs[0]["controls"][0]["kind"], "intedit");
}

// parity: PluginFeatures.RunMacroLeavesOutTheDialogsOfADocumentTheCallerCannotSee
#[test]
fn run_macro_omits_dialogs_for_hidden_document() {
    let mut f = Fixture::new();
    let mut values = Map::new();
    values.insert("n".to_owned(), json!(3));
    f.automation.next_run = Ok(LuaRun {
        outcome: "applied".to_owned(),
        message: String::new(),
        log: String::new(),
        file: "fade.lua".to_owned(),
        document: Some(DocumentId(2)),
        dialogs: vec![DialogAnswer {
            key: "0123456789abcdef".to_owned(),
            values,
            button: "OK".to_owned(),
            controls: Vec::new(),
        }],
    });
    let res = f
        .call(
            &chains(),
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" }),
        )
        .unwrap();
    assert!(res.get("dialogs").is_none());
}

// parity: PluginFeatures.RunMacroRejectsAKeyThatIsNotADialogKey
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

// parity: PluginFeatures.RunMacroSaysWhyItCouldNotStart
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
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "automation.run_macro",
            json!({ "file": "fade.lua", "macro": "Fade" })
        )),
        errors::NOT_FOUND
    );

    for (start, why) in [
        (MacroStart::NoDocument, "no_document"),
        (MacroStart::Ambiguous, "ambiguous"),
        (MacroStart::Disabled, "disabled"),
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

// parity: PluginFeatures.AMacroRunsOnTheSelectionThePluginSetJustBefore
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

// parity: PluginFeatures.MacroRanTellsSubscribersTheOutcomeAndTheAnswersToReplay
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

// parity: PluginFeatures.RunMacroTakesTheDialogsControlsInPlaceOfAKey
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

// parity: PluginFeatures.AnAnswerNeedsAKeyOrControls
#[test]
fn dialog_answer_needs_key_or_controls() {
    let mut f = Fixture::new();
    let res = f.call(
        &chains(),
        "automation.run_macro",
        json!({
            "file": "fade.lua",
            "macro": "Fade",
            "answers": [{ "values": { "n": 1 } }]
        }),
    );
    assert_eq!(err_code(&res), errors::INVALID_PARAMS);
}

// parity: PluginFeatures.MacroRanGivesEachDialogsControlsToAskAgain
#[test]
fn macro_ran_includes_dialog_controls_metadata() {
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

    let dialogs = vec![DialogAnswer {
        key: "0123456789abcdef".to_owned(),
        values: Map::new(),
        button: "OK".to_owned(),
        controls: vec![
            DialogControlInfo {
                name: "n".to_owned(),
                kind: "intedit".to_owned(),
                min: Some(0.0),
                max: Some(10.0),
                ..Default::default()
            },
            DialogControlInfo {
                name: "mode".to_owned(),
                kind: "dropdown".to_owned(),
                items: vec!["fast".to_owned(), "slow".to_owned()],
                ..Default::default()
            },
            DialogControlInfo {
                name: "keep".to_owned(),
                kind: "checkbox".to_owned(),
                label: "Keep it".to_owned(),
                ..Default::default()
            },
            DialogControlInfo {
                name: "f".to_owned(),
                kind: "floatedit".to_owned(),
                step: Some(0.5),
                ..Default::default()
            },
        ],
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
    let controls = events[0]["dialogs"][0]["controls"].as_array().unwrap();
    assert_eq!(controls.len(), 4);
    assert_eq!(controls[1]["items"][1], "slow");
    assert_eq!(controls[2]["label"], "Keep it");
    assert!(controls[3].get("min").is_none());
    assert_eq!(controls[3]["step"], 0.5);
}

// parity: PluginFeatures.CommandsListGivesHotkeysMacrosAndPluginCommandsByKind
#[test]
fn commands_list_gives_hotkeys_macros_and_plugin_commands_by_kind() {
    let mut f = Fixture::new();
    let res = f.call(&chains(), "commands.list", json!({})).unwrap();
    let mut kinds = HashMap::new();
    for c in res["commands"].as_array().unwrap() {
        kinds.insert(
            c["command"].as_str().unwrap().to_owned(),
            c["kind"].as_str().unwrap().to_owned(),
        );
    }
    assert_eq!(
        kinds.get("GLOBAL_SAVE_SUBS").map(String::as_str),
        Some("hotkey")
    );
    assert_eq!(
        kinds.get("macro:fade.lua:0").map(String::as_str),
        Some("macro")
    );
    assert_eq!(
        kinds
            .get("plugin.org.example.word-count.count")
            .map(String::as_str),
        Some("plugin")
    );

    let video = f
        .call(&chains(), "commands.list", json!({ "window": "video" }))
        .unwrap();
    for c in video["commands"].as_array().unwrap() {
        assert_eq!(c["kind"], "hotkey");
    }
}

// parity: PluginFeatures.CommandsRunStartsAMacroOrAnotherPluginsCommand
#[test]
fn commands_run_starts_macro_or_other_plugin_command() {
    let mut f = Fixture::new();
    f.call(
        &chains(),
        "commands.run",
        json!({ "command": "macro:fade.lua:0" }),
    )
    .unwrap();
    assert_eq!(f.automation.requests.len(), 1);
    assert_eq!(f.automation.requests[0].macro_name, "Fade");

    f.call(
        &chains(),
        "commands.run",
        json!({ "command": "plugin.org.example.word-count.count" }),
    )
    .unwrap();
    assert_eq!(f.plugins.runs, vec!["org.example.word-count/count"]);

    let self_caller = Caller {
        id: "plugin:org.example.word-count".to_owned(),
        label: "Word count".to_owned(),
        ..Default::default()
    };
    let refused = f.call(
        &self_caller,
        "commands.run",
        json!({ "command": "plugin.org.example.word-count.count" }),
    );
    assert_eq!(err_code(&refused), errors::REFUSED);
}

// parity: PluginFeatures.MarksBelongToTheCallingPlugin
#[test]
fn marks_belong_to_calling_plugin() {
    let mut f = Fixture::new();
    let set = f
        .call(
            &chains(),
            "marks.set",
            json!({
                "marks": [
                    { "line": 1, "colour": "warning", "tooltip": "Changed" },
                    { "line": 3, "colour": "danger", "tooltip": "Removed" }
                ]
            }),
        )
        .unwrap();
    assert_eq!(set["marked"], 2);
    f.call(
        &other(),
        "marks.set",
        json!({ "marks": [{ "line": 1, "colour": "accent", "tooltip": "Mine" }] }),
    )
    .unwrap();

    let list = f.call(&chains(), "marks.list", json!({})).unwrap();
    let arr = list["marks"].as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["colour"], "warning");
    assert_eq!(f.marks.snapshot().for_line(LineId(1)).len(), 2);

    f.call(&chains(), "marks.clear", json!({ "lines": [1] }))
        .unwrap();
    assert_eq!(
        f.call(&chains(), "marks.list", json!({})).unwrap()["marks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    f.call(&chains(), "marks.clear", json!({})).unwrap();
    assert!(
        f.call(&chains(), "marks.list", json!({})).unwrap()["marks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(f.marks.snapshot().for_line(LineId(1)).len(), 1);
}

// parity: PluginFeatures.MarksRefuseOtherCallersAndUnknownLines
#[test]
fn marks_refuse_other_callers_and_unknown_lines() {
    let mut f = Fixture::new();
    assert_eq!(
        err_code(&f.call(
            &ai_caller(),
            "marks.set",
            json!({ "marks": [{ "line": 1, "colour": "accent", "tooltip": "x" }] })
        )),
        errors::NOT_GRANTED
    );
    assert_eq!(
        err_code(&f.call(&ai_caller(), "marks.list", json!({}))),
        errors::NOT_GRANTED
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "marks.set",
            json!({ "marks": [{ "line": 99, "colour": "accent", "tooltip": "x" }] })
        )),
        errors::NOT_FOUND
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "marks.set",
            json!({ "marks": [{ "line": 1, "colour": "pink", "tooltip": "x" }] })
        )),
        errors::INVALID_PARAMS
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "marks.set",
            json!({ "marks": [{ "line": 1, "colour": "accent", "tooltip": "" }] })
        )),
        errors::INVALID_PARAMS
    );
}

// parity: PluginFeatures.ProblemsBelongToTheCallingPluginAndListInDocumentOrder
#[test]
fn problems_belong_to_calling_plugin_and_list_in_document_order() {
    let mut f = Fixture::new();
    let rev = f.docs.target_session().revision();
    let set = f
        .call(
            &chains(),
            "problems.set",
            json!({
                "revision": rev,
                "problems": [
                    { "line": 3, "from": 0, "to": 7, "severity": "warning", "message": "Second" },
                    {
                        "line": 1, "from": 6, "to": 11, "severity": "error", "message": "First", "code": "rule",
                        "fixes": [{ "title": "Use here", "edits": [{ "from": 6, "to": 11, "insert": "here" }] }]
                    }
                ]
            }),
        )
        .unwrap();
    assert_eq!(set["count"], 2);
    f.call(
        &other(),
        "problems.set",
        json!({
            "revision": rev,
            "set": "style",
            "problems": [{ "line": 1, "severity": "hint", "message": "Other" }]
        }),
    )
    .unwrap();

    let list = f.call(&ai_caller(), "problems.list", json!({})).unwrap();
    let probs = list["problems"].as_array().unwrap();
    assert_eq!(probs.len(), 3);
    assert_eq!(probs[0]["message"], "Other");
    assert_eq!(probs[1]["message"], "First");
    assert_eq!(probs[1]["source"]["id"], "example.chains");
    assert_eq!(probs[2]["message"], "Second");

    let warnings = f
        .call(&chains(), "problems.list", json!({ "severity": "warning" }))
        .unwrap();
    assert_eq!(warnings["problems"].as_array().unwrap().len(), 2);

    f.call(&other(), "problems.clear", json!({})).unwrap();
    assert_eq!(
        f.call(&chains(), "problems.list", json!({})).unwrap()["problems"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

// parity: PluginFeatures.AQuickFixIsOneUndoStepAndGoesStaleWhenTheLineChanges
#[test]
fn quick_fix_is_one_undo_step_and_goes_stale_when_line_changes() {
    let mut f = Fixture::new();
    let rev = f.docs.target_session().revision();
    f.call(
        &chains(),
        "problems.set",
        json!({
            "revision": rev,
            "problems": [{
                "line": 1, "from": 6, "to": 11, "severity": "error", "message": "First",
                "fixes": [{ "title": "Use here", "edits": [{ "from": 6, "to": 11, "insert": "here" }] }]
            }]
        }),
    )
    .unwrap();
    let id = f.call(&chains(), "problems.list", json!({})).unwrap()["problems"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = f.docs.target_session().history_size();
    let fixed = f
        .call(
            &ai_caller(),
            "problems.fix",
            json!({ "problem": id, "fix": 0 }),
        )
        .unwrap();
    assert_eq!(fixed["changed"], true);
    assert_eq!(f.docs.target_session().history_size(), before + 1);
    assert_eq!(
        f.docs
            .target_session()
            .document()
            .line(LineId(1))
            .unwrap()
            .text,
        b"Hello here"
    );

    let rev2 = f.docs.target_session().revision();
    f.call(
        &chains(),
        "problems.set",
        json!({
            "revision": rev2,
            "problems": [{
                "line": 3, "from": 0, "to": 7, "severity": "error", "message": "x",
                "fixes": [{ "title": "t", "edits": [{ "from": 0, "to": 7, "insert": "Admiral" }] }]
            }]
        }),
    )
    .unwrap();
    let later = f.call(&chains(), "problems.list", json!({})).unwrap()["problems"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.fix",
            json!({ "problem": "nope", "fix": 0 })
        )),
        errors::NOT_FOUND
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.fix",
            json!({ "problem": later, "fix": 3 })
        )),
        errors::INVALID_PARAMS
    );

    let rev3 = f.docs.target_session().revision();
    let mut touches = BTreeSet::new();
    touches.insert(LineId(3));
    let cmd = Command::new(b"Typed".to_vec(), rev3, touches, false, |doc| {
        let mut line = (**doc.line(LineId(3)).unwrap()).clone();
        line.text = b"Changed".to_vec();
        doc.replace_line(SharedLine::new(line))
    });
    f.docs.target_session_mut().run(cmd).unwrap();
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.fix",
            json!({ "problem": later, "fix": 0 })
        )),
        errors::STALE_REVISION
    );
}

// parity: PluginFeatures.ProblemsRefuseOtherCallersBadRangesAndAMovedRevision
#[test]
fn problems_refuse_other_callers_bad_ranges_and_moved_revision() {
    let mut f = Fixture::new();
    let rev = f.docs.target_session().revision();
    assert_eq!(
        err_code(&f.call(
            &ai_caller(),
            "problems.set",
            json!({
                "revision": rev,
                "problems": [{ "line": 1, "severity": "warning", "message": "x" }]
            })
        )),
        errors::NOT_GRANTED
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.set",
            json!({
                "revision": rev + 1,
                "problems": [{ "line": 1, "severity": "warning", "message": "x" }]
            })
        )),
        errors::STALE_REVISION
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.set",
            json!({
                "revision": rev,
                "problems": [{ "line": 99, "severity": "warning", "message": "x" }]
            })
        )),
        errors::NOT_FOUND
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.set",
            json!({
                "revision": rev,
                "problems": [{ "line": 1, "from": 8, "to": 4, "severity": "warning", "message": "x" }]
            })
        )),
        errors::INVALID_PARAMS
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "problems.set",
            json!({
                "revision": rev,
                "problems": [{ "line": 1, "from": 0, "to": 999, "severity": "warning", "message": "x" }]
            })
        )),
        errors::INVALID_PARAMS
    );
}

// parity: PluginFeatures.FramesComeScaledAsLumaOrBgra
#[test]
fn frames_come_scaled_as_luma_or_bgra() {
    let mut f = Fixture::new();
    let bgra = f
        .call(
            &chains(),
            "video.frames",
            json!({ "from": 2, "to": 6, "stride": 2, "maxEdge": 64, "format": "bgra" }),
        )
        .unwrap();
    assert_eq!(bgra["width"], 64);
    assert_eq!(bgra["height"], 36);
    let frames = bgra["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[1]["frame"], 4);
    let pixels = b64_decode(frames[1]["data"].as_str().unwrap().as_bytes()).unwrap();
    assert_eq!(pixels.len(), 64 * 36 * 4);
    assert_eq!(&pixels[5 * 4..5 * 4 + 4], &[5, 0, 4, 255]);

    let luma = f
        .call(&chains(), "video.frames", json!({ "from": 99, "to": 99 }))
        .unwrap();
    let grey = b64_decode(luma["frames"][0]["data"].as_str().unwrap().as_bytes()).unwrap();
    assert_eq!(grey.len(), 64 * 36);
    assert_eq!(grey[63], ((77u32 * 99 + 29 * 63 + 128) >> 8) as u8);

    let small = f
        .call(
            &chains(),
            "video.frames",
            json!({ "from": 0, "to": 0, "maxEdge": 32 }),
        )
        .unwrap();
    assert_eq!(small["width"], 32);
    assert_eq!(small["height"], 18);
    assert_eq!(
        b64_decode(small["frames"][0]["data"].as_str().unwrap().as_bytes())
            .unwrap()
            .len(),
        32 * 18
    );
}

// parity: PluginFeatures.FramesWithoutSubtitlesComeFromTheBatchPathUnchanged
#[test]
fn frames_without_subtitles_use_batch_path_unchanged() {
    let mut f = Fixture::new();
    let asks = [
        json!({ "from": 2, "to": 6, "stride": 2, "maxEdge": 64, "format": "bgra" }),
        json!({ "from": 0, "to": 9, "maxEdge": 16 }),
        json!({ "from": 99, "to": 99 }),
    ];
    for ask in asks {
        f.media.offer_small_frames = false;
        let one_by_one = f.call(&chains(), "video.frames", ask.clone()).unwrap();
        f.media.offer_small_frames = true;
        let batched = f.call(&chains(), "video.frames", ask).unwrap();
        assert_eq!(batched, one_by_one);
    }
    assert_eq!(f.media.small_asked.len(), 3);
    assert_eq!(f.media.small_asked[0].stride, 2);
    assert!(!f.media.small_asked[0].luma);

    f.media.small_asked.clear();
    f.call(
        &chains(),
        "video.frames",
        json!({ "from": 0, "to": 3, "subtitles": true }),
    )
    .unwrap();
    assert!(f.media.small_asked.is_empty());
    assert!(f.media.last_with_subtitles);

    f.media.small_frames_fail = true;
    let fallback = f
        .call(&chains(), "video.frames", json!({ "from": 0, "to": 3 }))
        .unwrap();
    assert_eq!(fallback["frames"].as_array().unwrap().len(), 4);
}

// parity: PluginFeatures.FramesKeepToTheLimits
#[test]
fn frames_keep_to_limits() {
    let mut f = Fixture::new();
    assert_eq!(
        err_code(&f.call(&chains(), "video.frames", json!({ "from": 5, "to": 4 }))),
        errors::INVALID_PARAMS
    );
    assert_eq!(
        err_code(&f.call(&chains(), "video.frames", json!({ "from": 0, "to": 256 }))),
        errors::INVALID_PARAMS
    );
    f.call(
        &chains(),
        "video.frames",
        json!({ "from": 0, "to": 99, "stride": 33 }),
    )
    .unwrap();
    assert_eq!(
        err_code(&f.call(&chains(), "video.frames", json!({ "from": 98, "to": 100 }))),
        errors::UNAVAILABLE
    );
    f.media.video_open = false;
    assert_eq!(
        err_code(&f.call(&chains(), "video.frames", json!({ "from": 0, "to": 0 }))),
        errors::UNAVAILABLE
    );
}

#[test]
fn frames_rejects_overflow_and_truncating_bounds() {
    let mut f = Fixture::new();
    let overflow_range = f.call(
        &chains(),
        "video.frames",
        json!({ "from": 0, "to": u64::MAX, "stride": 1 }),
    );
    assert_eq!(err_code(&overflow_range), errors::INVALID_PARAMS);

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

// parity: PluginFeatures.SetKeyframesSortsThemAndWritesAGrantedFile
#[test]
fn set_keyframes_sorts_and_writes_granted_file() {
    let mut f = Fixture::new();
    let plain = f
        .call(
            &chains(),
            "video.set_keyframes",
            json!({ "frames": [30, 0, 12, 30] }),
        )
        .unwrap();
    assert_eq!(plain["count"], 3);
    assert_eq!(f.keyframes.set, vec![0, 12, 30]);
    assert!(f.keyframes.written.is_none());

    let writable = f
        .api
        .grant_file(&chains().id, "/kf/ep01_keyframes.txt", true);
    let read_only = f.api.grant_file(&chains().id, "/kf/old.txt", false);
    let written = f
        .call(
            &chains(),
            "video.set_keyframes",
            json!({ "frames": [5], "file": writable }),
        )
        .unwrap();
    assert_eq!(written["file"], writable);
    assert_eq!(
        f.keyframes.written.as_deref(),
        Some("/kf/ep01_keyframes.txt")
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "video.set_keyframes",
            json!({ "frames": [5], "file": read_only })
        )),
        errors::READ_ONLY
    );
    assert_eq!(
        err_code(&f.call(
            &chains(),
            "video.set_keyframes",
            json!({ "frames": [5], "file": "f99" })
        )),
        errors::NOT_GRANTED
    );

    f.keyframes.problem = Some("No video is open.".to_owned());
    let refused = f.call(&chains(), "video.set_keyframes", json!({ "frames": [5] }));
    assert_eq!(err_reason(&refused), "not_set");
}

// parity: PluginFeatures.AnyPluginReachesWhatTheOfficialPluginsUse
#[test]
fn any_plugin_reaches_official_plugin_operations() {
    let mut f = Fixture::new();
    f.call(
        &chains(),
        "automation.run_macro",
        json!({ "file": "fade.lua", "macro": "Fade" }),
    )
    .unwrap();
    f.call(
        &chains(),
        "marks.set",
        json!({ "marks": [{ "line": 2, "colour": "success", "tooltip": "Ok" }] }),
    )
    .unwrap();
    f.call(&chains(), "video.frames", json!({ "from": 0, "to": 3 }))
        .unwrap();
    f.call(
        &chains(),
        "video.set_keyframes",
        json!({ "frames": [0, 24] }),
    )
    .unwrap();
}

// parity: PluginFeatures.AGroupMakesThePluginsStepsOneUndoStep
#[test]
fn group_makes_plugin_steps_one_undo_step() {
    let mut f = Fixture::new();
    let before = f.docs.target_session().history_size();
    f.call(
        &chains(),
        "document.group_begin",
        json!({ "name": "Clean up" }),
    )
    .unwrap();
    for (line, text) in [(1, "a"), (2, "b"), (3, "c")] {
        let p = set_text_params(f.docs.target_session(), line, text);
        f.call(&chains(), "document.apply", p).unwrap();
    }
    let ended = f.call(&chains(), "document.group_end", json!({})).unwrap();
    assert_eq!(ended["steps"], 3);
    assert_eq!(f.docs.target_session().history_size(), before + 1);
    let last_idx = f.docs.target_session().history_size() - 1;
    assert_eq!(
        f.docs.target_session().step_name(last_idx),
        Some(&b"Chains: Clean up"[..])
    );
    assert!(f.docs.target_session_mut().undo());
    assert_eq!(f.docs.target_session().history_cursor(), before - 1);
}

// parity: PluginFeatures.AGroupTheCommandLeftOpenEndsWhenTheCommandReturnsAndUndoesAsOne
#[test]
fn open_group_ends_when_command_returns_and_undoes_as_one() {
    let mut f = Fixture::new();
    let before = f.docs.target_session().history_cursor();
    f.call(
        &chains(),
        "document.group_begin",
        json!({ "name": "Chain" }),
    )
    .unwrap();
    let p1 = set_text_params(f.docs.target_session(), 1, "a");
    f.call(&chains(), "document.apply", p1).unwrap();
    f.call(
        &chains(),
        "commands.run",
        json!({ "command": "GLOBAL_SAVE_SUBS" }),
    )
    .unwrap();
    let p2 = set_text_params(f.docs.target_session(), 2, "b");
    f.call(&chains(), "document.apply", p2).unwrap();

    {
        let mut host = ApiHost {
            documents: Some(&mut f.docs),
            ..Default::default()
        };
        f.api.end_group(&chains().id, &mut host);
    }
    assert_eq!(
        err_code(&f.call(&chains(), "document.group_end", json!({}))),
        errors::INVALID_PARAMS
    );
    let last_idx = f.docs.target_session().history_size() - 1;
    assert_eq!(
        f.docs.target_session().step_name(last_idx),
        Some(&b"Chains: Chain"[..])
    );
    assert!(f.docs.target_session_mut().undo());
    assert_eq!(f.docs.target_session().history_cursor(), before);
}

// parity: PluginFeatures.SomeoneElsesStepEndsTheGroupAtThePluginsLastStep
#[test]
fn someone_elses_step_ends_group_at_plugins_last_step() {
    let mut f = Fixture::new();
    let start = f.docs.target_session().history_size();
    f.call(
        &chains(),
        "document.group_begin",
        json!({ "name": "Chain" }),
    )
    .unwrap();
    let p1 = set_text_params(f.docs.target_session(), 1, "a");
    f.call(&chains(), "document.apply", p1).unwrap();
    let p2 = set_text_params(f.docs.target_session(), 2, "b");
    f.call(&chains(), "document.apply", p2).unwrap();

    let rev = f.docs.target_session().revision();
    let mut touches = BTreeSet::new();
    touches.insert(LineId(3));
    let cmd = Command::new(b"Typed".to_vec(), rev, touches, false, |doc| {
        let mut line = (**doc.line(LineId(3)).unwrap()).clone();
        line.text = b"user".to_vec();
        doc.replace_line(SharedLine::new(line))
    });
    f.docs.target_session_mut().run(cmd).unwrap();
    {
        let mut host = ApiHost {
            documents: Some(&mut f.docs),
            ..Default::default()
        };
        f.api.document_changed(&mut host, DocumentId(1));
    }

    let p3 = set_text_params(f.docs.target_session(), 1, "after");
    f.call(&chains(), "document.apply", p3).unwrap();
    assert_eq!(
        err_code(&f.call(&chains(), "document.group_end", json!({}))),
        errors::INVALID_PARAMS
    );
    assert_eq!(f.docs.target_session().history_size(), start + 3);
    assert_eq!(
        f.docs.target_session().step_name(start),
        Some(&b"Chains: Chain"[..])
    );
    assert_eq!(
        f.docs.target_session().step_name(start + 1),
        Some(&b"Typed"[..])
    );
    assert_eq!(
        f.docs.target_session().step_name(start + 2),
        Some(&b"Chains: Step"[..])
    );
}

// parity: PluginFeatures.GroupsDontNest
#[test]
fn groups_do_not_nest() {
    let mut f = Fixture::new();
    f.call(&chains(), "document.group_begin", json!({ "name": "One" }))
        .unwrap();
    assert_eq!(
        err_code(&f.call(&chains(), "document.group_begin", json!({ "name": "Two" }))),
        errors::INVALID_PARAMS
    );
    assert_eq!(
        err_code(&f.call(&other(), "document.group_begin", json!({ "name": "Mine" }))),
        errors::BUSY
    );
    f.call(&chains(), "document.group_end", json!({})).unwrap();
    f.call(&other(), "document.group_begin", json!({ "name": "Mine" }))
        .unwrap();
}

// parity: PluginFeatures.GroupsAreForPluginsOnly
#[test]
fn groups_are_for_plugins_only() {
    let mut f = Fixture::new();
    let mcp = Caller {
        id: "mcp:c".to_owned(),
        label: "C".to_owned(),
        ..Default::default()
    };
    for caller in [ai_caller(), mcp] {
        assert_eq!(
            err_code(&f.call(&caller, "document.group_begin", json!({ "name": "x" }))),
            errors::NOT_GRANTED
        );
    }
    assert_eq!(
        err_code(&f.call(&chains(), "document.group_end", json!({}))),
        errors::INVALID_PARAMS
    );
}

// parity: PluginFeatures.APluginCommandWhoseConditionsFailIsListedDisabledAndRefused
#[test]
fn disabled_plugin_command_is_listed_disabled_and_refused() {
    let mut f = Fixture::new();
    f.plugins.installed[0].commands[0].enabled = false;
    f.plugins.installed[0].commands[0].disabled_reason = "Needs a selection".to_owned();
    let listed = f
        .call(&chains(), "commands.list", json!({ "query": "word-count" }))
        .unwrap();
    let entry = &listed["commands"][0];
    assert_eq!(entry["enabled"], false);
    assert_eq!(entry["disabledReason"], "Needs a selection");

    f.plugins.next_run = PluginRun {
        ok: false,
        reason: Some("disabled".to_owned()),
        message: "Needs a selection".to_owned(),
    };
    for (op, params) in [
        (
            "commands.run",
            json!({ "command": "plugin.org.example.word-count.count" }),
        ),
        (
            "plugins.run",
            json!({ "plugin": "org.example.word-count", "command": "count" }),
        ),
    ] {
        let refused = f.call(&chains(), op, params);
        assert_eq!(err_code(&refused), errors::REFUSED);
        assert_eq!(err_reason(&refused), "disabled");
        assert_eq!(refused.unwrap_err().message, "Needs a selection");
    }
}

// parity: PluginFeatures.AHandlerLearnsWhetherAnAiOrAnotherCallerRanIt
#[test]
fn handler_learns_whether_ai_or_api_caller_ran_it() {
    let mut f = Fixture::new();
    f.call(
        &chains(),
        "commands.run",
        json!({ "command": "plugin.org.example.word-count.count" }),
    )
    .unwrap();
    f.call(
        &ai_caller(),
        "plugins.run",
        json!({ "plugin": "org.example.word-count", "command": "count" }),
    )
    .unwrap();
    assert_eq!(f.plugins.vias, vec!["api", "ai"]);
}

// parity: PluginFeatures.StatusItemsChangeOnlyForTheirPlugin
#[test]
fn status_items_change_only_for_their_plugin() {
    let mut f = Fixture::new();
    let word_count = Caller {
        id: "plugin:org.example.word-count".to_owned(),
        label: "Word count".to_owned(),
        ..Default::default()
    };
    let set = f
        .call(
            &word_count,
            "status_items.set",
            json!({ "item": "words", "text": "12 words", "tone": "warning" }),
        )
        .unwrap();
    assert_eq!(set["item"], "words");
    assert_eq!(f.plugins.status_changes.len(), 1);
    let change = &f.plugins.status_changes[0];
    assert_eq!(change.text.as_deref(), Some("12 words"));
    assert_eq!(change.tone.as_deref(), Some("warning"));
    assert!(change.icon.is_none());
    assert!(change.visible.is_none());

    assert_eq!(
        err_code(&f.call(&word_count, "status_items.set", json!({ "item": "lines" }))),
        errors::NOT_FOUND
    );
    assert_eq!(
        err_code(&f.call(&ai_caller(), "status_items.set", json!({ "item": "words" }))),
        errors::NOT_GRANTED
    );
    assert_eq!(
        err_code(&f.call(
            &word_count,
            "status_items.set",
            json!({ "item": "words", "tone": "loud" })
        )),
        errors::INVALID_PARAMS
    );
}

// parity: PluginFeatures.ProblemsListFiltersByLinesSourceSeverityAndDropsStale
#[test]
fn problems_list_filters_by_lines_source_severity_and_drops_stale() {
    let mut f = Fixture::new();
    let rev = f.docs.target_session().revision();
    f.call(
        &chains(),
        "problems.set",
        json!({
            "revision": rev,
            "problems": [
                { "line": 3, "from": 0, "to": 3, "severity": "warning", "message": "L3 warn" },
                { "line": 1, "from": 5, "to": 10, "severity": "error", "message": "L1 late" },
                { "line": 1, "from": 0, "to": 5, "severity": "info", "message": "L1 early" }
            ]
        }),
    )
    .unwrap();
    f.call(
        &other(),
        "problems.set",
        json!({
            "revision": rev,
            "problems": [
                { "line": 2, "severity": "hint", "message": "L2 hint" },
                { "line": 3, "from": 2, "to": 5, "severity": "error", "message": "L3 err" }
            ]
        }),
    )
    .unwrap();

    let filtered = f
        .call(
            &ai_caller(),
            "problems.list",
            json!({ "lines": [3, 1], "severity": "warning" }),
        )
        .unwrap();
    let items = filtered["problems"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["message"], "L1 late");
    assert_eq!(items[1]["message"], "L3 warn");
    assert_eq!(items[2]["message"], "L3 err");

    let by_source = f
        .call(
            &ai_caller(),
            "problems.list",
            json!({ "lines": [2, 3], "source": "example.other" }),
        )
        .unwrap();
    let other_items = by_source["problems"].as_array().unwrap();
    assert_eq!(other_items.len(), 2);
    assert_eq!(other_items[0]["message"], "L2 hint");
    assert_eq!(other_items[1]["message"], "L3 err");

    let rev2 = f.docs.target_session().revision();
    let mut touches = BTreeSet::new();
    touches.insert(LineId(1));
    let cmd = Command::new(b"Edit".to_vec(), rev2, touches, false, |doc| {
        let mut line = (**doc.line(LineId(1)).unwrap()).clone();
        line.text = b"Changed line 1".to_vec();
        doc.replace_line(SharedLine::new(line))
    });
    f.docs.target_session_mut().run(cmd).unwrap();

    let after_edit = f
        .call(&ai_caller(), "problems.list", json!({ "lines": [1, 3] }))
        .unwrap();
    let kept = after_edit["problems"].as_array().unwrap();
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0]["message"], "L3 warn");
    assert_eq!(kept[1]["message"], "L3 err");
}

// parity: PluginFeatures.ProblemsListDoesNotWalkAllDocumentLines
#[test]
fn problems_list_does_not_walk_all_document_lines() {
    let mut f = Fixture::new();
    let rev = f.docs.target_session().revision();
    f.call(
        &other(),
        "problems.set",
        json!({
            "revision": rev,
            "problems": [{ "line": 2, "severity": "warning", "message": "L2 warn" }]
        }),
    )
    .unwrap();
    let listed = f
        .call(
            &ai_caller(),
            "problems.list",
            json!({ "lines": [2], "source": "example.other" }),
        )
        .unwrap();
    assert_eq!(listed["problems"].as_array().unwrap().len(), 1);
}
