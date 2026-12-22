use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hikari_ai::agent_controller::{AgentController, AgentWorkspaceHost, model_value};
use hikari_ai::cited_answer::{
    CitationSpan, SearchSuggestionsViewModel, cited_answer_html, search_suggestions_view, site_of,
};
use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
use hikari_ai::inline_controller::{
    CustomInlineAction, InlineAiController, InlineDocumentHost, InlineFailure, InlineLineEdit,
    InlineNotice, make_custom_ask, make_rewrite_ask, word_to_replace,
};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Role, preset_provider,
};
use hikari_ass::load_ass;
use hikari_document::{Document, DocumentTime, Line, LineId, SharedLine, SubtitleDocument};
use hikari_settings::{MemoryStorage, SettingValue, ids as setting_ids};
use hikari_subtitle::TimeField;

#[derive(Default)]
struct MemConfigStore {
    cfg: Mutex<Config>,
}

impl ConfigStore for MemConfigStore {
    fn load(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    fn save(&mut self, config: &Config) -> bool {
        *self.cfg.lock().unwrap() = config.clone();
        true
    }
}

#[derive(Default)]
struct MemKeyStore {
    keys: HashMap<String, String>,
}

impl KeyStore for MemKeyStore {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.keys.get(id).cloned().ok_or(KeyError::NotFound)
    }

    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.keys.insert(id.to_owned(), key.to_owned());
        Ok(())
    }

    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.keys.remove(id);
        Ok(())
    }
}

struct FakeInlineHost {
    doc_id: u64,
    doc: Mutex<SubtitleDocument>,
    active: Mutex<Option<LineId>>,
    selected: Mutex<Vec<LineId>>,
    revision: Mutex<i64>,
    translation_mode: Mutex<bool>,
    applied_turns: Mutex<Vec<(String, String, Vec<InlineLineEdit>)>>,
    spent: Mutex<f64>,
    daily_cap: Mutex<f64>,
}

impl FakeInlineHost {
    fn new(lines_text: &[(&str, i64, i64)]) -> Self {
        let mut doc = Document::new(load_ass(b"[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n").document);
        let mut ids = Vec::new();
        for (text, start_ms, end_ms) in lines_text {
            let line = Line {
                text: text.as_bytes().to_vec(),
                start: TimeField {
                    lexeme: Vec::new(),
                    value: DocumentTime::from_microseconds(start_ms * 1000),
                },
                end: TimeField {
                    lexeme: Vec::new(),
                    value: DocumentTime::from_microseconds(end_ms * 1000),
                },
                ..Line::default()
            };
            let shared = SharedLine::from(line);
            let id = doc.append_line(&shared).unwrap();
            ids.push(id);
        }
        let first = ids.first().copied();
        Self {
            doc_id: 1,
            doc: Mutex::new(doc),
            active: Mutex::new(first),
            selected: Mutex::new(ids),
            revision: Mutex::new(1),
            translation_mode: Mutex::new(false),
            applied_turns: Mutex::new(Vec::new()),
            spent: Mutex::new(0.0),
            daily_cap: Mutex::new(0.0),
        }
    }
}

impl InlineDocumentHost for FakeInlineHost {
    fn editing_target(&self) -> Option<u64> {
        Some(self.doc_id)
    }

    fn document(&self, doc_id: u64) -> Option<SubtitleDocument> {
        (doc_id == self.doc_id).then(|| self.doc.lock().unwrap().clone())
    }

    fn selection(&self, _doc_id: u64) -> (Option<LineId>, Vec<LineId>) {
        (
            *self.active.lock().unwrap(),
            self.selected.lock().unwrap().clone(),
        )
    }

    fn revision(&self, _doc_id: u64) -> i64 {
        *self.revision.lock().unwrap()
    }

    fn translation_mode(&self, _doc_id: u64) -> bool {
        *self.translation_mode.lock().unwrap()
    }

    fn apply_edits(
        &self,
        _doc_id: u64,
        _revision: i64,
        history_name: &str,
        review_turn: &str,
        edits: &[InlineLineEdit],
    ) -> bool {
        let mut doc = self.doc.lock().unwrap();
        for edit in edits {
            if let Some(shared) = doc.line(edit.line_id).cloned() {
                let mut line = (*shared).clone();
                if let Some(t) = &edit.text {
                    line.text = t.as_bytes().to_vec();
                }
                if let Some(tr) = &edit.translation {
                    line.translation = tr.as_bytes().to_vec();
                }
                let _ = doc.replace_line(SharedLine::from(line));
            }
        }
        *self.revision.lock().unwrap() += 1;
        self.applied_turns.lock().unwrap().push((
            history_name.to_owned(),
            review_turn.to_owned(),
            edits.to_vec(),
        ));
        true
    }

    fn spend(&self, dollars: f64) {
        *self.spent.lock().unwrap() += dollars;
    }

    fn spent_today(&self) -> f64 {
        *self.spent.lock().unwrap()
    }

    fn daily_cap(&self) -> f64 {
        *self.daily_cap.lock().unwrap()
    }
}

struct FakeAgentHost {
    project: Mutex<Option<String>>,
    opened_urls: Mutex<Vec<String>>,
}

impl FakeAgentHost {
    fn new(project: Option<&str>) -> Self {
        Self {
            project: Mutex::new(project.map(str::to_owned)),
            opened_urls: Mutex::new(Vec::new()),
        }
    }
}

impl AgentWorkspaceHost for FakeAgentHost {
    fn editing_target(&self) -> Option<u64> {
        Some(1)
    }

    fn all_tabs(&self) -> Vec<u64> {
        vec![1, 2]
    }

    fn document_title(&self, doc_id: u64) -> Option<String> {
        match doc_id {
            1 => Some("ep01.ass".to_owned()),
            2 => Some("ep02.ass".to_owned()),
            _ => None,
        }
    }

    fn project_folder(&self) -> Option<String> {
        self.project.lock().unwrap().clone()
    }

    fn open_url(&self, url: &str) -> bool {
        self.opened_urls.lock().unwrap().push(url.to_owned());
        true
    }
}

fn new_ai_features(
    with_model: bool,
    with_claude: bool,
) -> (AiFeatures, Arc<Mutex<AiSettingsStore>>) {
    let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();

    let mut cfg = Config::default();
    if with_model {
        let mut p = preset_provider(Preset::OpenAI, "openai", "OpenAI");
        p.models = vec![Model {
            id: "gpt-4o".to_owned(),
            name: "GPT-4o".to_owned(),
            ..Model::default()
        }];
        cfg.providers.push(p);
        cfg.roles
            .insert(Role::Chat, ModelRef::new("openai", "gpt-4o"));
    }

    let cfg_cell = Arc::new(Mutex::new(cfg));
    let ports = AiFeaturePorts {
        config_store: Some(Arc::new(move || {
            Box::new(MemConfigStore {
                cfg: Mutex::new(cfg_cell.lock().unwrap().clone()),
            })
        })),
        key_store: Some(Arc::new(|| Box::new(MemKeyStore::default()))),
        agent_on_path: Some(Arc::new(move |name| with_claude && name == "claude")),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(Arc::clone(&settings), ports);
    (ai, settings)
}

#[test]
fn inline_controller_custom_actions_and_agent_cli_readiness() {
    let (ai, settings) = new_ai_features(false, true);
    let host = Arc::new(FakeInlineHost::new(&[("Hello world", 0, 2000)]));
    let ctrl = InlineAiController::new(ai, Arc::clone(&settings), host);

    assert!(ctrl.on());
    assert!(!ctrl.ready().any);

    ctrl.set_actions(&[
        CustomInlineAction {
            name: "Make it formal".to_owned(),
            instruction: "Formal register".to_owned(),
            role: "chat".to_owned(),
            ask: false,
        },
        CustomInlineAction {
            name: "Explain the idiom".to_owned(),
            instruction: String::new(),
            role: "chat".to_owned(),
            ask: true,
        },
    ]);
    let loaded = ctrl.actions();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].display_label(), "Make it formal");
    assert_eq!(loaded[1].display_label(), "Explain the idiom…");
}

#[test]
fn inline_controller_shorten_respects_cps_warning_and_word_to_replace() {
    let (ai, settings) = new_ai_features(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::GRID_CPS_WARNING, SettingValue::Int(15))
        .unwrap();
    let host = Arc::new(FakeInlineHost::new(&[
        ("Hi", 0, 2000),
        ("This line is far too long for one second", 0, 1000),
    ]));
    let ctrl = InlineAiController::new(ai, settings, host);

    assert!(ctrl.ready().chat);
    let plan = ctrl.plan(
        &hikari_ai::inline_controller::make_inline_ask("shorten"),
        false,
    );
    assert_eq!(plan.send, 1);

    assert_eq!(word_to_replace("Hello world", 2, 2), Some((0, 5)));
    assert_eq!(word_to_replace("{\\i1}Hello{\\i0}", 2, 2), None);
    assert_eq!(word_to_replace("{\\i1}Hello{\\i0}", 7, 7), Some((5, 10)));
    assert_eq!(word_to_replace("don't stop", 2, 2), Some((0, 5)));
    assert_eq!(word_to_replace("Hello world", 0, 11), None);

    let ask_plan = ctrl.plan(&make_rewrite_ask("tighter"), true);
    assert_eq!(ask_plan.send, 1);
    let custom_plan = ctrl.plan(&make_custom_ask(0, "x"), true);
    assert_eq!(custom_plan.send, 0);
}

#[test]
fn inline_notice_trims_trailing_stop_before_next_sentence() {
    for detail in [
        "the provider refused the key",
        "the provider refused the key.",
        "the provider refused the key! ",
        "the provider refused the key?",
    ] {
        let notice = InlineNotice {
            end: "done".to_owned(),
            failed: vec![InlineFailure {
                row: 3,
                why: "failed".to_owned(),
                detail: detail.to_owned(),
            }],
            models_wait_for_trust: true,
            ..InlineNotice::default()
        };
        assert_eq!(
            notice.notice_text(),
            "Line 3 failed: the provider refused the key. This project’s translator and reviewer models are used once you trust its folder; your own ran instead."
        );
    }
}

#[test]
fn agent_controller_threads_models_links_and_cited_answer() {
    let (ai, settings) = new_ai_features(true, true);
    let host = Arc::new(FakeAgentHost::new(Some("/tmp/proj-a")));
    let ctrl = AgentController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn AgentWorkspaceHost>,
        None,
    );

    assert!(ctrl.on());
    assert!(ctrl.ready());
    let models = ctrl.models();
    assert!(models.iter().any(|m| m.agent == "claude"));
    assert!(models.iter().any(|m| m.text == "GPT-4o"));
    assert_eq!(ctrl.attachable().len(), 1);
    assert_eq!(ctrl.attachable()[0].title, "ep02.ass");

    let t1 = ctrl.new_thread().unwrap();
    ctrl.rename(&t1, "First thread");
    assert_eq!(ctrl.thread().unwrap().title, "First thread");
    ctrl.attach(2);
    assert_eq!(ctrl.thread().unwrap().attached.len(), 1);
    ctrl.detach(2);
    assert!(ctrl.thread().unwrap().attached.is_empty());

    let val = model_value(&ModelRef::new("openai", "gpt-4o"));
    ctrl.set_model(&val);
    assert_eq!(ctrl.thread().unwrap().model, val);

    assert!(ctrl.open_link("https://example.com/path"));
    assert!(!ctrl.open_link("file:///etc/passwd"));
    assert!(!ctrl.open_link("https://user:pass@example.com"));
    assert_eq!(host.opened_urls.lock().unwrap().len(), 1);

    let html = cited_answer_html(
        "Hello world",
        &[CitationSpan {
            start: 0,
            end: 5,
            index: 1,
        }],
        "#eef",
        "#112",
    );
    assert!(html.contains("cite:1"));
    assert_eq!(site_of("https://www.google.com/search?q=1"), "google.com");

    let suggestions = search_suggestions_view(
        "<a class=\"chip\" href=\"https://www.google.com/search?q=hi\">hi</a>",
    );
    assert_eq!(suggestions.chips.len(), 1);
    assert_eq!(
        SearchSuggestionsViewModel::surface_color_rgb(false),
        (0xfa, 0xfa, 0xfa)
    );
    assert_eq!(
        SearchSuggestionsViewModel::surface_color_rgb(true),
        (0x1f, 0x1f, 0x1f)
    );

    let switched_count = Arc::new(AtomicUsize::new(0));
    let sc = Arc::clone(&switched_count);
    ctrl.on_switched(Arc::new(move || {
        sc.fetch_add(1, Ordering::SeqCst);
    }));
    ctrl.shutdown();
}

#[test]
fn agent_thread_exports_qt_final_markdown() {
    let folder = std::env::temp_dir().join(format!("hikari-agent-md-{}", std::process::id()));
    let threads = folder.join("ai").join("threads");
    std::fs::create_dir_all(&threads).unwrap();
    std::fs::write(
        threads.join("tmd.json"),
        r#"{"version":1,"id":"tmd","title":"Fix the karaoke — ep01","renamed":true,"created":1000,"updated":2000,"mode":"auto","history":[],"items":[{"kind":"user","text":"Retime line 2"},{"kind":"text","text":"Done.\nSee the guide.","citations":[{"index":1,"title":"Timing guide","url":"https://example.com/timing"},{"index":2,"title":"ASS spec","url":"https://example.com/ass"}]},{"kind":"change","name":"Shift times","title":"Line 2"},{"kind":"tool","name":"ignored"},{"kind":"text","text":"Anything else?"}],"files":[],"cost":0,"costUnknown":false,"contextTokens":0,"cap":2.0,"allowed":[],"project":""}"#,
    )
    .unwrap();
    let (ai, settings) = new_ai_features(true, true);
    let ctrl = AgentController::new(
        ai,
        settings,
        Arc::new(FakeAgentHost::new(None)) as Arc<dyn AgentWorkspaceHost>,
        Some(folder.clone()),
    );

    let out = folder.join("export.md");
    assert!(ctrl.export_markdown("tmd", &out));
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "# Fix the karaoke — ep01\n\n**You:** Retime line 2\n\nDone.\nSee the guide.\n\n[1] [Timing guide](https://example.com/timing)\n[2] [ASS spec](https://example.com/ass)\n\n- Shift times (Line 2)\n\nAnything else?\n\n"
    );
    assert!(!ctrl.export_markdown("missing", &folder.join("missing.md")));
    ctrl.shutdown();
    let _ = std::fs::remove_dir_all(&folder);
}
