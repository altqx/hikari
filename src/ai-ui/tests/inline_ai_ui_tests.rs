use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, TestAppContext};
use hikari_ai::agent_controller::{AgentController, AgentWorkspaceHost};
use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
use hikari_ai::inline_controller::{
    CustomInlineAction, InlineAiController, InlineDocumentHost, InlineFailure, InlineLineEdit,
    InlineNotice, InlineRequestsPort, make_inline_ask, make_rewrite_ask, make_translate_ask,
};
use hikari_ai::providers::{
    AiError, Config, ConfigStore, ErrorKind, Finished, KeyError, KeyStore, Model, ModelRef, Preset,
    Role, StreamEvent, StreamId, Usage, preset_provider,
};
use hikari_ai::requests::{EventSink, TranslateSink};
use hikari_ai_ui::{
    CMD_AI_ACTIONS, CMD_REPEAT_AI_ACTION, InlineAiBarView, InlineAiMenuItem, build_inline_ai_menu,
    register_ai_commands,
};
use hikari_ass::load_ass;
use hikari_document::{Document, DocumentTime, Line, LineId, SharedLine, SubtitleDocument};
use hikari_settings::{MemoryStorage, SettingValue, ids as setting_ids};
use hikari_shell::{CommandRegistry, is_ai_command, set_active_theme};
use hikari_subtitle::TimeField;
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use serde_json::{Value, json};

#[derive(Default)]
struct MemStore {
    cfg: Config,
    keys: HashMap<String, String>,
}

struct SharedConfig(Arc<Mutex<MemStore>>);
impl ConfigStore for SharedConfig {
    fn load(&self) -> Config {
        self.0.lock().unwrap().cfg.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0.lock().unwrap().cfg = config.clone();
        true
    }
}

struct SharedKeys(Arc<Mutex<MemStore>>);
impl KeyStore for SharedKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.0
            .lock()
            .unwrap()
            .keys
            .get(id)
            .cloned()
            .ok_or(KeyError::NotFound)
    }
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0
            .lock()
            .unwrap()
            .keys
            .insert(id.to_owned(), key.to_owned());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().keys.remove(id);
        Ok(())
    }
}

type CompleteHandler = Arc<dyn Fn(Role, &Value) -> Result<String, AiError> + Send + Sync>;
type TranslateHandler = Arc<
    dyn Fn(&Value, Option<&hikari_ai::requests::TranslateProgress>) -> Result<Value, AiError>
        + Send
        + Sync,
>;

struct ScriptedPort {
    next_id: AtomicU64,
    complete_calls: Mutex<Vec<(Role, Value)>>,
    translate_calls: Mutex<Vec<Value>>,
    on_complete: Mutex<Option<CompleteHandler>>,
    on_translate: Mutex<Option<TranslateHandler>>,
}

impl ScriptedPort {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            complete_calls: Mutex::new(Vec::new()),
            translate_calls: Mutex::new(Vec::new()),
            on_complete: Mutex::new(None),
            on_translate: Mutex::new(None),
        }
    }

    fn set_complete(&self, f: CompleteHandler) {
        *self.on_complete.lock().unwrap() = Some(f);
    }

    fn set_translate(&self, f: TranslateHandler) {
        *self.on_translate.lock().unwrap() = Some(f);
    }
}

impl InlineRequestsPort for ScriptedPort {
    fn complete(&self, role: Role, request: Value, sink: EventSink, _project: &str) -> StreamId {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.complete_calls
            .lock()
            .unwrap()
            .push((role, request.clone()));
        let handler = self.on_complete.lock().unwrap().clone();
        let res = match handler {
            Some(f) => f(role, &request),
            None => Ok("REWRITTEN".to_owned()),
        };
        match res {
            Ok(text) => sink(StreamEvent::Finished(Finished {
                text,
                usage: Usage::default(),
                ..Finished::default()
            })),
            Err(err) => sink(StreamEvent::Failed(err)),
        }
        id
    }

    fn request_translation(&self, params: Value, sink: TranslateSink, _project: &str) -> StreamId {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.translate_calls.lock().unwrap().push(params.clone());
        let handler = self.on_translate.lock().unwrap().clone();
        let res = match handler {
            Some(f) => f(&params, sink.progress.as_ref()),
            None => {
                let src = params
                    .get("sourceLanguage")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let lines = params
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut out = Vec::with_capacity(lines.len());
                for (i, l) in lines.iter().enumerate() {
                    let key = l.get("key").and_then(Value::as_u64).unwrap_or(0);
                    let raw = l.get("text").and_then(Value::as_str).unwrap_or("");
                    let upper = raw.to_ascii_uppercase();
                    let translated = if src.is_empty() {
                        upper
                    } else {
                        format!("{src}: {upper}")
                    };
                    out.push(json!({
                        "key": key,
                        "text": translated,
                        "review": if i == 1 { "needs_review" } else { "approved" },
                        "issues": if i == 1 { json!(["check tone"]) } else { json!([]) },
                    }));
                }
                if let Some(p) = &sink.progress {
                    p(&json!({"stage": "translate", "done": out.len(), "total": out.len()}));
                }
                Ok(json!({ "lines": out }))
            }
        };
        (sink.done)(res);
        id
    }

    fn cancel(&self, _id: StreamId) {}
}

struct TestInlineHost {
    doc_id: u64,
    doc: Mutex<SubtitleDocument>,
    active: Mutex<Option<LineId>>,
    selected: Mutex<Vec<LineId>>,
    revision: Mutex<i64>,
    translation_mode: Mutex<bool>,
    source_language: Mutex<String>,
    history: Mutex<Vec<(String, String, Vec<InlineLineEdit>)>>,
    unconfirmed_lines: Mutex<Vec<LineId>>,
    port: Arc<ScriptedPort>,
}

impl TestInlineHost {
    fn new(lines_text: &[(&str, i64, i64)], port: Arc<ScriptedPort>) -> Self {
        let mut doc = Document::new(
            load_ass(b"[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n")
                .document,
        );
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
            ids.push(doc.append_line(&shared).unwrap());
        }
        let first = ids.first().copied();
        Self {
            doc_id: 1,
            doc: Mutex::new(doc),
            active: Mutex::new(first),
            selected: Mutex::new(ids),
            revision: Mutex::new(1),
            translation_mode: Mutex::new(false),
            source_language: Mutex::new(String::new()),
            history: Mutex::new(Vec::new()),
            unconfirmed_lines: Mutex::new(Vec::new()),
            port,
        }
    }

    fn line_text(&self, row: usize) -> String {
        let doc = self.doc.lock().unwrap();
        let line = doc.lines().nth(row).expect("row");
        String::from_utf8_lossy(&line.text).into_owned()
    }

    fn line_translation(&self, row: usize) -> String {
        let doc = self.doc.lock().unwrap();
        let line = doc.lines().nth(row).expect("row");
        String::from_utf8_lossy(&line.translation).into_owned()
    }

    fn edit_by_hand(&self, row: usize, new_text: &str) {
        let mut doc = self.doc.lock().unwrap();
        let id = doc.lines().nth(row).expect("row").id;
        let mut line = (**doc.line(id).unwrap()).clone();
        line.text = new_text.as_bytes().to_vec();
        doc.replace_line(SharedLine::from(line));
        *self.revision.lock().unwrap() += 1;
    }

    fn history_steps(&self) -> usize {
        self.history.lock().unwrap().len()
    }
}

impl InlineDocumentHost for TestInlineHost {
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
    fn source_language(&self, _doc_id: u64) -> String {
        self.source_language.lock().unwrap().clone()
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
                if edit.unconfirmed == Some(true) {
                    self.unconfirmed_lines.lock().unwrap().push(edit.line_id);
                }
                let _ = doc.replace_line(SharedLine::from(line));
            }
        }
        *self.revision.lock().unwrap() += 1;
        self.history.lock().unwrap().push((
            history_name.to_owned(),
            review_turn.to_owned(),
            edits.to_vec(),
        ));
        true
    }
    fn requests_override(&self) -> Option<Arc<dyn InlineRequestsPort>> {
        Some(Arc::clone(&self.port) as Arc<dyn InlineRequestsPort>)
    }
}

struct DummyAgentHost;
impl AgentWorkspaceHost for DummyAgentHost {}

fn setup_theme(cx: &mut TestAppContext) {
    let resolved = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    cx.update(|cx| {
        set_active_theme("light", resolved, cx);
    });
}

fn setup_ai(
    with_models: bool,
    with_claude: bool,
) -> (
    AiFeatures,
    Arc<Mutex<AiSettingsStore>>,
    Arc<Mutex<MemStore>>,
) {
    let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mem = Arc::new(Mutex::new(MemStore::default()));
    if with_models {
        let mut p = preset_provider(Preset::OpenAI, "openai", "OpenAI");
        p.models = vec![Model {
            id: "gpt-4o".to_owned(),
            name: "GPT-4o".to_owned(),
            ..Model::default()
        }];
        let mut g = mem.lock().unwrap();
        g.cfg.providers.push(p);
        g.cfg
            .roles
            .insert(Role::Chat, ModelRef::new("openai", "gpt-4o"));
        g.cfg
            .roles
            .insert(Role::Translator, ModelRef::new("openai", "gpt-4o"));
        g.cfg
            .roles
            .insert(Role::Reviewer, ModelRef::new("openai", "gpt-4o"));
        g.keys.insert("openai".to_owned(), "sk-test".to_owned());
    }
    let m1 = Arc::clone(&mem);
    let m2 = Arc::clone(&mem);
    let ports = AiFeaturePorts {
        config_store: Some(Arc::new(move || Box::new(SharedConfig(Arc::clone(&m1))))),
        key_store: Some(Arc::new(move || Box::new(SharedKeys(Arc::clone(&m2))))),
        agent_on_path: Some(Arc::new(move |n| with_claude && n == "claude")),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(Arc::clone(&settings), ports);
    (ai, settings, mem)
}

// parity: InlineAiTest::theMenusOfferTheActionsOnlyWithAiOn
#[gpui::test]
fn inline_ai_menus_offer_actions_only_with_ai_on(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(&[("Hello world", 0, 2000)], port));
    let ctrl = InlineAiController::new(ai.clone(), Arc::clone(&settings), host);

    assert!(ctrl.on());
    assert!(is_ai_command(CMD_AI_ACTIONS));
    assert!(is_ai_command(CMD_REPEAT_AI_ACTION));

    let mut reg = CommandRegistry::new();
    let ctrl_on = ctrl.clone();
    let ctrl_last = ctrl.clone();
    register_ai_commands(
        &mut reg,
        Arc::new(move || ctrl_on.on()),
        Arc::new(move || ctrl_last.last().is_some()),
    );

    cx.read(|cx| {
        assert!(reg.availability(CMD_AI_ACTIONS, cx).is_enabled());
        assert!(!reg.availability(CMD_REPEAT_AI_ACTION, cx).is_enabled());
    });
    let menu = build_inline_ai_menu(&ctrl, false, None);
    assert!(
        menu.iter()
            .any(|i| matches!(i, InlineAiMenuItem::Action { id, .. } if id == "inlineAiRewrite"))
    );
    assert!(
        menu.iter()
            .any(|i| matches!(i, InlineAiMenuItem::Action { id, .. } if id == "inlineAiShorten"))
    );

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    ai.sync_setting(setting_ids::AI_OFF);
    assert!(!ctrl.on());
    assert!(build_inline_ai_menu(&ctrl, false, None).is_empty());
    cx.read(|cx| {
        assert!(!reg.availability(CMD_AI_ACTIONS, cx).is_visible());
    });
}

// parity: InlineAiTest::customActionsFollowASeparatorAndAskingOnesEndInAnEllipsis
#[gpui::test]
fn inline_ai_custom_actions_follow_separator_and_asking_ones_end_in_ellipsis(
    cx: &mut TestAppContext,
) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(&[("Hello", 0, 2000)], port));
    let ctrl = InlineAiController::new(ai, settings, host);

    let before = build_inline_ai_menu(&ctrl, false, None);
    assert!(
        before
            .iter()
            .any(|i| matches!(i, InlineAiMenuItem::Separator { visible: false, .. }))
    );
    assert!(before.iter().any(
        |i| matches!(i, InlineAiMenuItem::EditActions { label, .. } if label == "Edit actions")
    ));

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
    let after = build_inline_ai_menu(&ctrl, false, None);
    let sep_pos = after
        .iter()
        .position(|i| matches!(i, InlineAiMenuItem::Separator { id, visible: true } if id == "inlineAiCustomSeparator"))
        .expect("visible custom separator");
    assert!(
        matches!(&after[sep_pos + 1], InlineAiMenuItem::Action { id, label, .. } if id == "inlineAiCustom0" && label == "Make it formal")
    );
    assert!(
        matches!(&after[sep_pos + 2], InlineAiMenuItem::Action { id, label, .. } if id == "inlineAiCustom1" && label == "Explain the idiom…")
    );
}

// parity: InlineAiTest::anAgentCliAloneLeavesTheActionsOff
#[gpui::test]
fn inline_ai_agent_cli_alone_leaves_actions_off(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(false, true);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(&[("Hello", 0, 2000)], port));
    let ctrl = InlineAiController::new(ai, settings, host);

    assert!(ctrl.on());
    assert!(!ctrl.ready().any);
    let menu = build_inline_ai_menu(&ctrl, false, None);
    assert!(
        menu.iter()
            .all(|i| !matches!(i, InlineAiMenuItem::Action { enabled: true, .. }))
    );
}

// parity: InlineAiTest::autoRewriteWritesOneReviewTurnAndOneHistoryStep
#[gpui::test]
fn inline_ai_auto_rewrite_writes_one_review_turn_and_one_history_step(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "auto")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    port.set_complete(Arc::new(|_, _| Ok("Tighter line".to_owned())));
    let host = Arc::new(TestInlineHost::new(
        &[("First line", 0, 2000), ("Second line", 2000, 4000)],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    assert!(ctrl.start(&make_rewrite_ask("make tighter"), false, None, None, None));
    assert_eq!(host.history_steps(), 1);
    assert_eq!(host.line_text(0), "Tighter line");
    assert_eq!(host.line_text(1), "Tighter line");
}

// parity: InlineAiTest::suggestSynonymsTakesTheWordAtTheCaretOrAOneWordSelection
#[gpui::test]
fn inline_ai_suggest_synonyms_takes_word_at_caret_or_one_word_selection(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(
        &[("{\\i1}Quick{\\i0} brown fox", 0, 2000)],
        port,
    ));
    let ctrl = InlineAiController::new(ai, settings, host);

    let line = "{\\i1}Quick{\\i0} brown fox";
    assert_eq!(ctrl.synonym_word(7, 7, line).as_deref(), Some("Quick"));
    assert_eq!(ctrl.synonym_word(5, 10, line).as_deref(), Some("Quick"));
    assert_eq!(ctrl.synonym_word(2, 2, line), None);
    assert_eq!(ctrl.synonym_word(5, 15, line), None);
    assert_eq!(ctrl.synonym_word(7, 7, "different text"), None);
}

// parity: InlineAiTest::aChosenSynonymReplacesOnlyTheWordAsOneHistoryStepEvenInManual
#[gpui::test]
fn inline_ai_chosen_synonym_replaces_only_word_as_one_history_step_even_in_manual(
    cx: &mut TestAppContext,
) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "manual")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    port.set_complete(Arc::new(|_, _| Ok("swift\nfast\nbrisk".to_owned())));
    let host = Arc::new(TestInlineHost::new(
        &[("The quick fox", 0, 2000)],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    assert!(ctrl.suggest_synonyms(6, 6, "The quick fox"));
    let state = ctrl.synonyms().expect("synonyms state");
    assert_eq!(state.state, "found");
    assert!(state.words.contains(&"swift".to_owned()));

    assert!(ctrl.use_synonym("swift"));
    assert_eq!(host.history_steps(), 1);
    assert_eq!(host.line_text(0), "The swift fox");
}

// parity: InlineAiTest::aSynonymForALineEditedMeanwhileChangesNothing
#[gpui::test]
fn inline_ai_synonym_for_line_edited_meanwhile_changes_nothing(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    port.set_complete(Arc::new(|_, _| Ok("swift\nfast".to_owned())));
    let host = Arc::new(TestInlineHost::new(
        &[("The quick fox", 0, 2000)],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    assert!(ctrl.suggest_synonyms(6, 6, "The quick fox"));
    host.edit_by_hand(0, "Edited by hand");
    assert!(!ctrl.use_synonym("swift"));
    assert_eq!(host.history_steps(), 0);
    assert_eq!(host.line_text(0), "Edited by hand");
}

// parity: InlineAiTest::onlyTheLineEditorsMenusOfferSynonyms
#[gpui::test]
fn inline_ai_only_line_editors_menus_offer_synonyms(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(&[("Hello world", 0, 2000)], port));
    let ctrl = InlineAiController::new(ai, settings, host);

    let grid_menu = build_inline_ai_menu(&ctrl, false, Some("Hello"));
    assert!(
        !grid_menu
            .iter()
            .any(|i| matches!(i, InlineAiMenuItem::Synonyms { .. }))
    );

    let editor_menu = build_inline_ai_menu(&ctrl, true, Some("Hello"));
    assert!(
        editor_menu
            .iter()
            .any(|i| matches!(i, InlineAiMenuItem::Synonyms { enabled: true, .. }))
    );
}

// parity: InlineAiTest::manualResultsWaitForApplyAndSkipEditedLines
#[gpui::test]
fn inline_ai_manual_results_wait_for_apply_and_skip_edited_lines(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "manual")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    port.set_complete(Arc::new(|_, _| Ok("Polished".to_owned())));
    let host = Arc::new(TestInlineHost::new(
        &[("Line one", 0, 2000), ("Line two", 2000, 4000)],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );
    let bar = cx.new(|_| InlineAiBarView::new(ctrl.clone()));

    assert!(ctrl.start(&make_rewrite_ask("polish"), false, None, None, None));
    assert_eq!(host.history_steps(), 0);
    assert_eq!(ctrl.results().len(), 2);

    host.edit_by_hand(0, "Manual edit");
    ctrl.refreshed();
    let rows = ctrl.results();
    assert!(rows[0].stale);
    assert!(!rows[1].stale);

    bar.update(cx, |b, cx| {
        assert!(b.apply_all_fresh(cx));
    });
    assert_eq!(host.line_text(0), "Manual edit");
    assert_eq!(host.line_text(1), "Polished");
}

// parity: InlineAiTest::discardWritesNothing
#[gpui::test]
fn inline_ai_discard_writes_nothing(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "manual")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    port.set_complete(Arc::new(|_, _| Ok("Changed".to_owned())));
    let host = Arc::new(TestInlineHost::new(
        &[("Original", 0, 2000)],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );
    let bar = cx.new(|_| InlineAiBarView::new(ctrl.clone()));

    assert!(ctrl.start(&make_rewrite_ask("change"), false, None, None, None));
    bar.update(cx, |b, cx| b.discard(cx));
    assert!(ctrl.results().is_empty());
    assert_eq!(host.history_steps(), 0);
    assert_eq!(host.line_text(0), "Original");
}

// parity: InlineAiTest::shortenSendsTheLinesOverTheCpsWarningSetting
#[gpui::test]
fn inline_ai_shorten_sends_lines_over_cps_warning_setting(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::GRID_CPS_WARNING, SettingValue::Int(15))
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    port.set_complete(Arc::new(|_, _| Ok("Short".to_owned())));
    let host = Arc::new(TestInlineHost::new(
        &[
            ("OK", 0, 2000),
            (
                "This subtitle line has way too many characters for one second",
                0,
                1000,
            ),
        ],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    assert!(ctrl.start(&make_inline_ask("shorten"), false, None, None, None));
    assert_eq!(port.complete_calls.lock().unwrap().len(), 1);
    assert_eq!(host.line_text(0), "OK");
    assert_eq!(host.line_text(1), "Short");
}

// parity: InlineAiTest::translateInTranslationModeWritesTheTranslationAndMarksLinesThatNeedReview
#[gpui::test]
fn inline_ai_translate_in_translation_mode_writes_translation_and_marks_review(
    cx: &mut TestAppContext,
) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "auto")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(
        &[
            ("{\\i1}hello{\\i0} there", 0, 2000),
            ("second line", 2000, 4000),
        ],
        Arc::clone(&port),
    ));
    *host.translation_mode.lock().unwrap() = true;
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    assert!(ctrl.start(&make_translate_ask("French"), false, None, None, None));
    assert_eq!(host.line_text(0), "{\\i1}hello{\\i0} there");
    assert_eq!(host.line_translation(0), "{\\i1}HELLO{\\i0} THERE");
    assert_eq!(host.line_translation(1), "SECOND LINE");
    assert_eq!(host.unconfirmed_lines.lock().unwrap().len(), 1);
    assert_eq!(ctrl.notice().review, vec![2]);
    assert!(ctrl.notice().unconfirmed);
}

// parity: InlineAiTest::aTranslationRunShowsItsProgressInTheOriginalTextPanel
#[gpui::test]
fn inline_ai_translation_run_shows_progress_in_original_text_panel(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(
        &[("one", 0, 1000), ("two", 1000, 2000)],
        Arc::clone(&port),
    ));
    let ctrl = InlineAiController::new(ai, settings, host);
    let bar = cx.new(|_| InlineAiBarView::new(ctrl.clone()));

    assert!(ctrl.start(&make_translate_ask("French"), false, None, None, None));
    let progress = ctrl.progress();
    assert_eq!(progress.action, "translate");
    assert_eq!(progress.done, 2);
    assert_eq!(progress.total, 2);

    bar.update(cx, |b, cx| {
        assert!(b.is_visible());
        b.set_translation_shown_elsewhere(true, cx);
        assert!(!b.is_visible());
    });
}

// parity: InlineAiTest::aFailedTranslationRunReportsInTheOriginalTextPanel
#[gpui::test]
fn inline_ai_failed_translation_run_reports_in_original_text_panel(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    let port = Arc::new(ScriptedPort::new());
    port.set_translate(Arc::new(|_, _| {
        Err(AiError::with_detail(ErrorKind::Unauthorized, "bad api key"))
    }));
    let host = Arc::new(TestInlineHost::new(&[("one", 0, 1000)], Arc::clone(&port)));
    let ctrl = InlineAiController::new(ai, settings, host);
    let bar = cx.new(|_| InlineAiBarView::new(ctrl.clone()));

    assert!(ctrl.start(&make_translate_ask("French"), false, None, None, None));
    bar.read_with(cx, |b, _| {
        let notice = b.notice();
        assert_eq!(notice.failed.len(), 1);
        assert!(notice.warns());
        assert!(b.notice_text().contains("bad api key"));
    });
}

// parity: InlineAiTest::aFailedLineEndsAsASentenceBeforeTheNextPart
#[gpui::test]
fn inline_ai_failed_line_ends_as_sentence_before_next_part(cx: &mut TestAppContext) {
    setup_theme(cx);
    for detail in [
        "the provider refused the key",
        "the provider refused the key.",
        "the provider refused the key! ",
        "the provider refused the key?",
        "the provider refused the key。",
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

// parity: InlineAiTest::translateSendsTheSourceLanguageOnlyWhenOneIsSet
#[gpui::test]
fn inline_ai_translate_sends_source_language_only_when_set(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "auto")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(
        &[("{\\i1}hello{\\i0} there", 0, 2000)],
        Arc::clone(&port),
    ));
    *host.translation_mode.lock().unwrap() = true;
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    assert!(ctrl.start(&make_translate_ask("English"), false, None, None, None));
    assert_eq!(host.line_translation(0), "{\\i1}HELLO{\\i0} THERE");
    assert!(
        port.translate_calls.lock().unwrap()[0]
            .get("sourceLanguage")
            .is_none()
    );

    *host.source_language.lock().unwrap() = " Japanese ".to_owned();
    assert!(ctrl.start(&make_translate_ask("English"), false, None, None, None));
    assert_eq!(
        host.line_translation(0),
        "Japanese: {\\i1}HELLO{\\i0} THERE"
    );
    assert_eq!(
        port.translate_calls.lock().unwrap()[1]
            .get("sourceLanguage")
            .and_then(Value::as_str),
        Some("Japanese")
    );
}

// parity: InlineAiTest::aProviderAddedWhileRunningIsInEveryModelListAtOnce
#[gpui::test]
fn inline_ai_provider_added_while_running_is_in_every_model_list_at_once(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(false, false);
    let port = Arc::new(ScriptedPort::new());
    let host = Arc::new(TestInlineHost::new(&[("Hello", 0, 1000)], port));
    let inline = InlineAiController::new(ai.clone(), Arc::clone(&settings), host);
    let agent = AgentController::new(
        ai.clone(),
        Arc::clone(&settings),
        Arc::new(DummyAgentHost),
        None,
    );

    assert!(!inline.ready().chat);
    assert!(!agent.models().iter().any(|m| m.text == "Fresh"));

    let agent_changed = Arc::new(AtomicUsize::new(0));
    let inline_changed = Arc::new(AtomicUsize::new(0));
    let ac = Arc::clone(&agent_changed);
    let ic = Arc::clone(&inline_changed);
    agent.on_models_changed(Arc::new(move || {
        ac.fetch_add(1, Ordering::SeqCst);
    }));
    inline.on_changed(Arc::new(move || {
        ic.fetch_add(1, Ordering::SeqCst);
    }));

    let mut added = preset_provider(Preset::OpenAI, "openai", "OpenAI");
    added.models = vec![Model {
        id: "fresh".to_owned(),
        name: "Fresh".to_owned(),
        ..Model::default()
    }];
    {
        let provs = ai.providers().expect("providers");
        let mut guard = provs.lock().unwrap();
        guard.add(added, "sk-test").unwrap();
    }
    agent.notify_providers_changed();
    inline.notify_providers_changed();

    assert!(agent_changed.load(Ordering::SeqCst) >= 1);
    assert!(inline_changed.load(Ordering::SeqCst) >= 1);
    assert!(agent.models().iter().any(|m| m.text == "Fresh"));
    assert!(inline.ready().chat);

    {
        let provs = ai.providers().expect("providers");
        let mut guard = provs.lock().unwrap();
        guard.remove("openai").unwrap();
    }
    agent.notify_providers_changed();
    inline.notify_providers_changed();
    assert!(!agent.models().iter().any(|m| m.text == "Fresh"));
    agent.shutdown();
}

// parity: InlineAiTest::wholeFileTranslationBatchesRunChangedAndSkipsUnchangedRefreshes
#[gpui::test]
fn inline_ai_whole_file_translation_batches_run_changed_and_skips_unchanged_refreshes(
    cx: &mut TestAppContext,
) {
    setup_theme(cx);
    let (ai, settings, _) = setup_ai(true, false);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENT_MODE, "manual")
        .unwrap();
    let port = Arc::new(ScriptedPort::new());
    let specs: Vec<(String, i64, i64)> = (0..300)
        .map(|i| (format!("Line {i}"), i * 1000, (i + 1) * 1000))
        .collect();
    let refs: Vec<(&str, i64, i64)> = specs.iter().map(|(s, a, b)| (s.as_str(), *a, *b)).collect();
    let host = Arc::new(TestInlineHost::new(&refs, Arc::clone(&port)));
    let ctrl = InlineAiController::new(
        ai,
        settings,
        Arc::clone(&host) as Arc<dyn InlineDocumentHost>,
    );

    let run_changed_count = Arc::new(AtomicUsize::new(0));
    let rc = Arc::clone(&run_changed_count);
    ctrl.on_run_changed(Arc::new(move || {
        rc.fetch_add(1, Ordering::SeqCst);
    }));

    assert!(ctrl.start(&make_translate_ask("French"), false, None, None, None));
    assert!(
        run_changed_count.load(Ordering::SeqCst) <= 10,
        "expected batched runChanged, got {}",
        run_changed_count.load(Ordering::SeqCst)
    );
    assert_eq!(ctrl.results().len(), 300);

    run_changed_count.store(0, Ordering::SeqCst);
    for _ in 0..5 {
        ctrl.refreshed();
    }
    assert_eq!(run_changed_count.load(Ordering::SeqCst), 0);

    host.edit_by_hand(0, "by hand");
    ctrl.refreshed();
    assert!(run_changed_count.load(Ordering::SeqCst) >= 1);
    let after = ctrl.results();
    assert_eq!(after.len(), 300);
    assert!(after[0].stale);
    assert!(!after[1].stale);
    let fresh_keys: Vec<u64> = after.iter().filter(|r| !r.stale).map(|r| r.key).collect();
    assert_eq!(fresh_keys.len(), 299);
}
