#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gpui::{AppContext as _, Entity, TestAppContext};
use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession, DraftChange, Selection};
use hikari_grammar::{GrammarFinding, byte_to_utf16, group_of_rule, project};
use hikari_i18n::I18n;
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    I18nEntity, I18nHandle, ProblemsEntity, SettingsEntity, SettingsHandle, SettingsPageState,
};
use hikari_spelling::{fake::FakeSpelling, read_word_list};
use hikari_spelling_ui::{
    CheckPanelMode, EditorSpellContext, GettingStartedGrammarControl, GrammarBackend,
    GrammarDialect, GrammarServiceEntity, HarperGrammarBackend, SpellCheckerPanel,
    SpellingServiceEntity, SpellingSettingsPageView, controller::EditorRole, credits_entries,
    grammar::GrammarConfig, is_spelling_ui_registered, register_spelling_ui,
};
use hikari_subtitle::{DocumentTime, SubtitleFormat};
use hikari_task_pool::TaskPool;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-grammar-ui-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Deterministic rule-accurate [`GrammarBackend`] mirroring Harper's rules (`AnA`, `Their`, `SpellCheck`).
struct DeterministicHarperBackend {
    running: AtomicBool,
    checks: AtomicUsize,
}

impl DeterministicHarperBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            running: AtomicBool::new(false),
            checks: AtomicUsize::new(0),
        })
    }

    fn checks_count(&self) -> usize {
        self.checks.load(Ordering::SeqCst)
    }
}

impl GrammarBackend for DeterministicHarperBackend {
    fn configure(&self, config: &GrammarConfig) {
        if config.dialect.is_on() {
            self.running.store(true, Ordering::SeqCst);
        } else {
            self.running.store(false, Ordering::SeqCst);
        }
    }

    fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn check_plain_text(
        &self,
        text: &str,
        config: &GrammarConfig,
    ) -> Result<Vec<GrammarFinding>, String> {
        if !config.dialect.is_on() {
            return Ok(Vec::new());
        }
        self.running.store(true, Ordering::SeqCst);
        self.checks.fetch_add(1, Ordering::SeqCst);
        let mut dict_words: Vec<String> = read_word_list(&config.user_dictionary)
            .into_iter()
            .map(|w| w.to_lowercase())
            .collect();
        if let Some(proj) = &config.project_dictionary {
            dict_words.extend(read_word_list(proj).into_iter().map(|w| w.to_lowercase()));
        }

        let mut out = Vec::new();
        let mut pos = 0;
        while let Some(rel) = text[pos..].find("a apple") {
            let at = pos + rel;
            let start = byte_to_utf16(text, at);
            let end = byte_to_utf16(text, at + 1);
            out.push(GrammarFinding {
                start,
                end,
                message: "Use `an` instead of `a`.".to_owned(),
                rule: "AnA".to_owned(),
                suggestions: vec!["an".to_owned()],
                word: false,
            });
            pos = at + 7;
        }

        let mut pos = 0;
        while let Some(rel) = text[pos..].find("Their going") {
            let at = pos + rel;
            let start = byte_to_utf16(text, at);
            let end = byte_to_utf16(text, at + 5);
            out.push(GrammarFinding {
                start,
                end,
                message: "Did you mean `They're`?".to_owned(),
                rule: "PossessiveYour".to_owned(),
                suggestions: vec!["They're".to_owned()],
                word: false,
            });
            pos = at + 11;
        }

        if !config.hunspell_on {
            let mut pos = 0;
            while let Some(rel) = text[pos..].find("tomorow") {
                let at = pos + rel;
                if !dict_words.iter().any(|w| w == "tomorow") {
                    let start = byte_to_utf16(text, at);
                    let end = byte_to_utf16(text, at + 7);
                    out.push(GrammarFinding {
                        start,
                        end,
                        message: "Did you mean to spell `tomorow` this way?".to_owned(),
                        rule: "SpellCheck".to_owned(),
                        suggestions: vec!["tomorrow".to_owned()],
                        word: true,
                    });
                }
                pos = at + 7;
            }
        }
        Ok(out)
    }
}

fn write_dic(dir: &Path, lang: &str, words: &[&str]) {
    fs::create_dir_all(dir).expect("dict dir");
    fs::write(dir.join(format!("{lang}.aff")), b"").expect("aff");
    let mut body = format!("{}\n", words.len());
    for w in words {
        body.push_str(w);
        body.push('\n');
    }
    fs::write(dir.join(format!("{lang}.dic")), body.as_bytes()).expect("dic");
}

fn ass_session(script_info: &str, events: &str) -> DocumentSession {
    let raw = format!(
        "[Script Info]\nScriptType: v4.00+\n{script_info}\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    let doc = hikari_subtitle::Document::new(load_ass(raw.as_bytes()).document);
    let first = doc.lines().next().map(|l| l.id);
    let mut session = DocumentSession::new(doc, false);
    if let Some(first) = first {
        session.set_selection(Selection::single(first));
    }
    session
}

fn srt_session(text: &str) -> DocumentSession {
    let raw = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
    );
    let mut parts = load_ass(raw.as_bytes()).document;
    parts.format = SubtitleFormat::Srt;
    let doc = hikari_subtitle::Document::new(parts);
    let first = doc.lines().next().map(|l| l.id);
    let mut session = DocumentSession::new(doc, false);
    if let Some(id) = first {
        session.set_selection(Selection::single(id));
    }
    session
}

fn dialogue(text: &str, sec: usize) -> String {
    let s = sec % 59;
    format!("Dialogue: 0,0:00:{s:02}.00,0:00:{s:02}.50,Default,,0,0,0,,{text}\n")
}

fn comment(text: &str, sec: usize) -> String {
    let s = sec % 59;
    format!("Comment: 0,0:00:{s:02}.00,0:00:{s:02}.50,Default,,0,0,0,,{text}\n")
}

fn line_text(session: &DocumentSession, row: usize) -> String {
    let line = session.document().lines().nth(row).expect("line");
    String::from_utf8_lossy(&line.text).into_owned()
}

struct Harness {
    settings: Entity<SettingsEntity>,
    i18n_entity: Entity<I18nEntity>,
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    backend: Arc<DeterministicHarperBackend>,
    grammar_dir: PathBuf,
}

fn start(cx: &mut TestAppContext, home: &Path, hunspell: bool) -> Harness {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::for_build(false)));
    let i18n_entity = cx.new(|_| I18nEntity::bundled());
    let problems = cx.new(|_| ProblemsEntity::new());
    cx.update(|cx| {
        cx.set_global(SettingsHandle(settings.clone()));
        cx.set_global(I18nHandle(i18n_entity.clone()));
    });

    let dict_dir = home.join("Dictionary");
    if hunspell {
        write_dic(
            &dict_dir,
            "en_US",
            &["Hello", "world", "The", "I", "have", "it"],
        );
    }
    let pool = Arc::new(TaskPool::new(2));
    let loader = hunspell.then(|| FakeSpelling::loader(None));
    let s_clone = settings.clone();
    let spelling =
        cx.new(|cx| SpellingServiceEntity::new(s_clone, vec![dict_dir], loader, pool, cx));

    let grammar_dir = home.join("Harper");
    let backend = DeterministicHarperBackend::new();
    let g_settings = settings.clone();
    let g_spelling = Some(spelling.clone());
    let g_dir = grammar_dir.clone();
    let g_backend: Arc<dyn GrammarBackend> = backend.clone();
    let grammar = cx.new(|cx| {
        GrammarServiceEntity::new(g_settings, g_spelling, Some(problems), g_dir, g_backend, cx)
    });

    Harness {
        settings,
        i18n_entity,
        spelling,
        grammar,
        backend,
        grammar_dir,
    }
}

fn grammar_on(cx: &mut TestAppContext, h: &Harness, lang: i64) {
    h.settings.update(cx, |s, cx| {
        let _ = s.set(ids::GRAMMAR_LANGUAGE, lang, cx);
    });
}

fn ctx_for(raw: &str, format: SubtitleFormat, show_tags: bool) -> EditorSpellContext {
    EditorSpellContext {
        raw_text: raw.to_owned(),
        format,
        show_tags,
        is_comment: false,
        effect: String::new(),
    }
}

fn run_walk_to_done(
    cx: &mut TestAppContext,
    h: &Harness,
    doc_id: u64,
    session: &mut DocumentSession,
    i18n: &I18n,
) -> hikari_spelling_ui::GrammarWalkViewState {
    let mut state = h
        .grammar
        .update(cx, |g, cx| g.start_walk(doc_id, session, i18n, cx));
    for _ in 0..64 {
        if !state.walking {
            break;
        }
        state = h
            .grammar
            .update(cx, |g, cx| g.step_walk(doc_id, session, i18n, cx));
    }
    state
}

// parity: GrammarUiTests::offByDefaultStartsNoHelper
#[gpui::test]
fn off_by_default_starts_no_helper(cx: &mut TestAppContext) {
    let dir = TempDir::new("off-by-default");
    let h = start(cx, dir.path(), false);
    let i18n = I18n::bundled();
    let mut session = ass_session("", &dialogue("I has a apple.", 1));

    assert_eq!(
        h.settings
            .read_with(cx, |s, _| s.integer(ids::GRAMMAR_LANGUAGE, WindowId(0))),
        0
    );
    assert!(!h.grammar.read_with(cx, |g, _| g.grammar_on()));
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for("So I has a apple.", SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty())
    );
    assert!(h.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, 6).is_none()
    }));
    assert!(!h.grammar_dir.exists());
    assert!(!h.grammar.read_with(cx, |g, _| g.is_helper_running()));

    let state = h
        .grammar
        .update(cx, |g, cx| g.start_walk(0, &mut session, &i18n, cx));
    assert!(!state.on);
    assert!(!state.found);
    assert!(!h.grammar_dir.exists());
}

// parity: GrammarUiTests::underlinesAndTheirMenu
#[gpui::test]
fn underlines_and_their_menu(cx: &mut TestAppContext) {
    let dir = TempDir::new("underlines-menu");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let text = r"{\i1}Their{\i0} going to the store, I has a apple.";
    let mut session = ass_session("", &dialogue(text, 1));
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(h.grammar.read_with(cx, |g, _| g.is_helper_running()));
    let article = text.find("a apple").unwrap();
    let marks = h
        .grammar
        .read_with(cx, |g, _| g.editor_mark_ranges_utf16(EditorRole::Text));
    assert!(marks.contains(&(article..article + 1)));

    let finding = h
        .grammar
        .read_with(cx, |g, _| {
            g.editor_grammar_at(EditorRole::Text, article).cloned()
        })
        .expect("AnA finding");
    assert_eq!(finding.rule, "AnA");
    assert_eq!(finding.group_name, "Miscellaneous");
    assert_eq!(finding.suggestions, vec!["an".to_owned()]);
    assert!(!finding.word);

    let menu = h
        .grammar
        .read_with(cx, |g, _| {
            g.editor_menu_at(EditorRole::Text, article, &i18n)
        })
        .expect("menu");
    assert_eq!(menu.suggestions, vec!["an".to_owned()]);
    assert_eq!(
        menu.ignore_rule_detail.as_deref(),
        Some("Turns off Miscellaneous")
    );
    assert!(menu.add_actions.is_empty());

    let replaced = h
        .grammar
        .update(cx, |g, _| {
            g.replace_editor_grammar(&mut session, EditorRole::Text, article, "an")
        })
        .expect("replace");
    assert!(replaced);
    let fixed = r"{\i1}Their{\i0} going to the store, I has an apple.";
    assert_eq!(line_text(&session, 0), fixed);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting grammar errors in the text field"
    );

    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(fixed, SubtitleFormat::Ass, false),
            false,
            &i18n,
            cx,
        );
    });
    let shown = project(fixed).text;
    assert_eq!(shown, "Their going to the store, I has an apple.");
    let their = h
        .grammar
        .read_with(cx, |g, _| g.editor_grammar_at(EditorRole::Text, 1).cloned())
        .expect("Their finding");
    assert_eq!(their.text, "Their");
    assert!(!their.suggestions.is_empty());
    let replaced2 = h
        .grammar
        .update(cx, |g, _| {
            g.replace_editor_grammar(&mut session, EditorRole::Text, 1, "They're")
        })
        .expect("replace Their");
    assert!(replaced2);
    assert!(line_text(&session, 0).contains("They're"));
}

// parity: GrammarUiTests::ignoreThisRuleAndUndo
#[gpui::test]
fn ignore_this_rule_and_undo(cx: &mut TestAppContext) {
    let dir = TempDir::new("ignore-undo");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let text = "I has a apple.";
    let article = text.find("a apple").unwrap();
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    let finding = h
        .grammar
        .read_with(cx, |g, _| {
            g.editor_grammar_at(EditorRole::Text, article).cloned()
        })
        .unwrap();
    let misc_idx = group_of_rule("AnA").unwrap();
    assert_eq!(finding.group_index, misc_idx);

    h.grammar
        .update(cx, |g, cx| g.ignore_rule_group(misc_idx, &i18n, cx));
    assert!(!h.settings.read_with(cx, |s, _| {
        s.boolean(ids::GRAMMAR_GROUP_MISCELLANEOUS, WindowId(0))
    }));
    let toast = h
        .grammar
        .read_with(cx, |g, _| g.toast().cloned())
        .expect("toast");
    assert_eq!(toast.undo_label, "Undo");
    assert!(toast.heading.contains("Miscellaneous"));

    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty())
    );

    assert!(h.grammar.update(cx, |g, cx| g.undo_ignore_rule(cx)));
    assert!(h.settings.read_with(cx, |s, _| {
        s.boolean(ids::GRAMMAR_GROUP_MISCELLANEOUS, WindowId(0))
    }));
    assert!(h.grammar.read_with(cx, |g, _| g.toast().is_none()));
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_mark_ranges_utf16(EditorRole::Text))
            .contains(&(article..article + 1))
    );
}

// parity: GrammarUiTests::spellingIsMarkedOnceAndWordsReachBoth
#[gpui::test]
fn spelling_is_marked_once_and_words_reach_both(cx: &mut TestAppContext) {
    let dir = TempDir::new("marked-once");
    let h = start(cx, dir.path(), true);
    grammar_on(cx, &h, 1);
    h.spelling.update(cx, |s, cx| s.set_spelling_on(true, cx));
    let i18n = I18n::bundled();

    let text = "I have it tomorow.";
    let word = text.find("tomorow").unwrap();
    let spell_marks = h.spelling.read_with(cx, |s, _| {
        s.editor_marks_utf16(&ctx_for(text, SubtitleFormat::Ass, true))
    });
    assert!(spell_marks.iter().any(|r| r.start == word));

    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(h.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, word).is_none()
    }));

    h.spelling.update(cx, |s, cx| s.set_spelling_on(false, cx));
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    let finding = h
        .grammar
        .read_with(cx, |g, _| {
            g.editor_grammar_at(EditorRole::Text, word).cloned()
        })
        .expect("tomorow marked by grammar when spelling off");
    assert!(finding.word);
    assert_eq!(finding.text, "tomorow");
    let menu = h
        .grammar
        .read_with(cx, |g, _| g.editor_menu_at(EditorRole::Text, word, &i18n))
        .unwrap();
    assert_eq!(menu.add_actions[0].label, "Add “tomorow” to dictionary");

    assert!(
        h.grammar
            .update(cx, |g, cx| g.add_word("tomorow", false, cx))
    );
    assert!(
        h.spelling
            .read_with(cx, |s, _| s.added_words())
            .contains(&"tomorow".to_owned())
    );
    let harper_words = fs::read_to_string(h.grammar_dir.join("dictionary.txt")).unwrap();
    assert!(harper_words.lines().any(|l| l == "tomorow"));

    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(h.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, word).is_none()
    }));

    h.spelling.update(cx, |s, cx| s.set_spelling_on(true, cx));
    assert!(
        h.spelling
            .read_with(cx, |s, _| s.editor_marks_utf16(&ctx_for(
                text,
                SubtitleFormat::Ass,
                true
            )))
            .is_empty()
    );
}

// parity: GrammarUiTests::aProjectWordGoesToTheProjectsDictionaryAndHarperReadsIt
#[gpui::test]
fn a_project_word_goes_to_the_projects_dictionary_and_harper_reads_it(cx: &mut TestAppContext) {
    let dir = TempDir::new("project-word");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let show = dir.path().join("show");
    fs::create_dir_all(show.join(".hikari")).unwrap();
    h.spelling
        .update(cx, |s, cx| s.set_project_root(Some(show.clone()), cx));
    h.grammar
        .update(cx, |g, cx| g.set_project_root(Some(show.clone()), cx));

    let text = "Their going to the store tomorow.";
    let word = text.find("tomorow").unwrap();
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    let menu = h
        .grammar
        .read_with(cx, |g, _| g.editor_menu_at(EditorRole::Text, word, &i18n))
        .unwrap();
    assert_eq!(menu.add_actions.len(), 2);
    assert_eq!(
        menu.add_actions[0].label,
        "Add “tomorow” to project dictionary"
    );
    assert_eq!(menu.add_actions[1].label, "Add “tomorow” to my dictionary");
    assert_eq!(menu.add_actions[0].icon_role, "dictionary-add");
    assert_eq!(menu.add_actions[1].icon_role, "dictionary-add");

    assert!(
        h.grammar
            .update(cx, |g, cx| g.add_word("tomorow", true, cx))
    );
    assert_eq!(
        fs::read_to_string(show.join(".hikari/dictionary.txt")).unwrap(),
        "tomorow\n"
    );
    assert!(
        !h.grammar_dir.join("dictionary.txt").exists()
            || !fs::read_to_string(h.grammar_dir.join("dictionary.txt"))
                .unwrap()
                .contains("tomorow")
    );

    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(h.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, 0).is_some()
    }));
    assert!(h.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, word).is_none()
    }));
}

// parity: GrammarUiTests::wordsAddedWithoutASpellCheckerStay
#[gpui::test]
fn words_added_without_a_spell_checker_stay(cx: &mut TestAppContext) {
    let dir = TempDir::new("words-stay");
    let i18n = I18n::bundled();
    let text = "Their going to the store tomorow.";
    let word = text.find("tomorow").unwrap();

    {
        let h = start(cx, dir.path(), false);
        grammar_on(cx, &h, 1);
        h.grammar.update(cx, |g, cx| {
            g.check_editor(
                EditorRole::Text,
                &ctx_for(text, SubtitleFormat::Ass, true),
                false,
                &i18n,
                cx,
            );
        });
        assert!(h.grammar.read_with(cx, |g, _| {
            g.editor_grammar_at(EditorRole::Text, word).is_some()
        }));
        assert!(
            h.grammar
                .update(cx, |g, cx| g.add_word("tomorow", false, cx))
        );
    }

    let h2 = start(cx, dir.path(), false);
    grammar_on(cx, &h2, 1);
    h2.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(h2.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, 0).is_some()
    }));
    assert!(h2.grammar.read_with(cx, |g, _| {
        g.editor_grammar_at(EditorRole::Text, word).is_none()
    }));
    assert!(
        h2.grammar
            .update(cx, |g, cx| g.add_word("Hikarisub", false, cx))
    );
    let words: Vec<String> = fs::read_to_string(h2.grammar_dir.join("dictionary.txt"))
        .unwrap()
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert!(words.contains(&"tomorow".to_owned()));
    assert!(words.contains(&"Hikarisub".to_owned()));
}

// parity: GrammarUiTests::translationModeChecksTheTranslation
#[gpui::test]
fn translation_mode_checks_the_translation(cx: &mut TestAppContext) {
    let dir = TempDir::new("tl-mode");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(
                r"Their going to the store.\Nfine",
                SubtitleFormat::Ass,
                true,
            ),
            true,
            &i18n,
            cx,
        );
        g.check_editor(
            EditorRole::Translation,
            &ctx_for("I has a apple.", SubtitleFormat::Ass, true),
            true,
            &i18n,
            cx,
        );
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty())
    );
    assert!(!h.grammar.read_with(cx, |g, _| {
        g.editor_marks(EditorRole::Translation).is_empty()
    }));
}

// parity: GrammarUiTests::carriedTagsAreLeftOutOfTheMarks
#[gpui::test]
fn carried_tags_are_left_out_of_the_marks(cx: &mut TestAppContext) {
    let dir = TempDir::new("carried-tags");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let stored = r"{\i1}I has a apple.";
    let shown = "I has a apple.";
    let article = shown.find("a apple").unwrap();
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Translation,
            &ctx_for(stored, SubtitleFormat::Ass, false),
            true,
            &i18n,
            cx,
        );
    });
    let ranges = h.grammar.read_with(cx, |g, _| {
        g.editor_mark_ranges_utf16(EditorRole::Translation)
    });
    assert!(ranges.contains(&(article..article + 1)));
    for r in &ranges {
        assert!(r.end <= shown.encode_utf16().count());
    }
    let finding = h
        .grammar
        .read_with(cx, |g, _| {
            g.editor_grammar_at(EditorRole::Translation, article)
                .cloned()
        })
        .unwrap();
    assert_eq!(finding.rule, "AnA");
}

// parity: GrammarUiTests::walkStopsWhenAnotherFileIsEdited
#[gpui::test]
fn walk_stops_when_another_file_is_edited(cx: &mut TestAppContext) {
    let dir = TempDir::new("walk-stops");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..60 {
        events.push_str(&dialogue(
            if i % 20 == 5 {
                "I has a apple."
            } else {
                "This line is fine."
            },
            i,
        ));
    }
    let mut first = ass_session("", &events);
    let second = ass_session(
        "",
        &(dialogue("One.", 1) + &dialogue("Two.", 2) + &dialogue("Three.", 3)),
    );
    let active_second = second.selection().active;

    let started = h
        .grammar
        .update(cx, |g, cx| g.start_walk(0, &mut first, &i18n, cx));
    assert!(started.walking);

    h.grammar
        .update(cx, |g, cx| g.notify_active_document_changed(1, &i18n, cx));
    let state = h.grammar.read_with(cx, |g, _| g.walk_state(0, &i18n));
    assert!(state.cancelled);
    assert_eq!(state.problem, "Another file is open in the editor.");
    assert!(!state.found);
    assert_eq!(second.selection().active, active_second);
    assert_eq!(line_text(&second, 0), "One.");
}

// parity: GrammarUiTests::walkFollowsTheSettings
#[gpui::test]
fn walk_follows_the_settings(cx: &mut TestAppContext) {
    let dir = TempDir::new("walk-follows");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..12 {
        events.push_str(&dialogue(
            if i % 4 == 1 {
                "Their going with a apple."
            } else {
                "This line is fine."
            },
            i + 1,
        ));
    }
    let mut session = ass_session("", &events);
    let state = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(state.done);
    assert!(state.found);
    assert!(state.count >= 6);
    let group_idx = state.group_index.unwrap();
    let group_name = state.group_name.clone();
    let count = state.count;

    h.grammar
        .update(cx, |g, cx| g.set_group(group_idx, false, cx));
    let after_off = h.grammar.read_with(cx, |g, _| g.walk_state(0, &i18n));
    assert!(after_off.done);
    assert_eq!(after_off.count, count);
    assert_ne!(after_off.group_name, group_name);

    h.grammar
        .update(cx, |g, cx| g.set_group(group_idx, true, cx));
    grammar_on(cx, &h, 2);
    let restarted = h.grammar.read_with(cx, |g, _| g.walk_state(0, &i18n));
    assert!(!restarted.done);
    let finished = h
        .grammar
        .update(cx, |g, cx| g.step_walk(0, &mut session, &i18n, cx));
    assert!(finished.done);
    assert_eq!(finished.checked, 12);
    assert!(finished.found);
    assert_eq!(finished.index, 1);
}

// parity: GrammarUiTests::settingsPage
#[gpui::test]
fn settings_page(cx: &mut TestAppContext) {
    let dir = TempDir::new("settings-page");
    let h = start(cx, dir.path(), false);
    cx.update(|cx| register_spelling_ui(h.spelling.clone(), h.grammar.clone(), cx));
    assert!(cx.update(|cx| is_spelling_ui_registered(cx)));

    let page_state = cx.new(|_| SettingsPageState::default());
    let view = SpellingSettingsPageView::new(
        h.i18n_entity.clone(),
        h.settings.clone(),
        h.spelling.clone(),
        h.grammar.clone(),
        page_state,
    );
    assert_eq!(view.dialect_option_count(), 5);
    assert_eq!(cx.read(|cx| view.dialect_index(cx)), 0);
    assert!(!cx.read(|cx| view.groups_enabled(cx)));

    let groups = cx.read(|cx| view.groups(cx));
    assert_eq!(groups.len(), 15);
    assert_eq!(groups[0].title, "Proper nouns");
    assert!(groups[0].enabled);
    let total_rules: usize = groups.iter().map(|g| g.rule_count).sum();
    assert_eq!(total_rules, 961);

    cx.update(|cx| view.set_dialect_index(2, cx));
    assert!(cx.read(|cx| view.groups_enabled(cx)));
    assert!(
        cx.read(|cx| view.licence_notice(cx))
            .contains("Harper 3.1.0")
    );
    assert!(
        credits_entries()
            .iter()
            .any(|(name, _, _)| *name == "Harper")
    );
}

// parity: GrammarUiTests::panelWalksTheFileInTheBackground
#[gpui::test]
fn panel_walks_the_file_in_the_background(cx: &mut TestAppContext) {
    let dir = TempDir::new("panel-walk");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..120 {
        events.push_str(&dialogue(
            if i % 40 == 5 {
                "I has a apple."
            } else {
                "This line is fine."
            },
            i,
        ));
    }
    let mut session = ass_session("", &events);
    let started = h
        .grammar
        .update(cx, |g, cx| g.start_walk(0, &mut session, &i18n, cx));
    assert!(started.walking);
    assert_eq!(started.total, 120);

    let mut state = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(state.done);
    assert_eq!(state.checked, 120);
    assert!(state.found);
    assert_eq!(state.line, 6);
    assert_eq!(state.index, 1);
    assert!(state.count >= 3);
    assert_eq!(state.rule, "AnA");

    state = h
        .grammar
        .update(cx, |g, cx| g.walk_replace(&mut session, "an", &i18n, cx))
        .expect("replace");
    assert_eq!(line_text(&session, 5), "I has an apple.");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting grammar errors in the text field"
    );
    assert!(state.found);
    assert!(state.line > 6);

    let group_name = state.group_name.clone();
    state = h
        .grammar
        .update(cx, |g, cx| g.walk_ignore_rule(&mut session, &i18n, cx));
    let ignored_idx = state.ignored_group.expect("ignored group");
    assert_eq!(state.ignored_group_name, group_name);
    if state.found {
        assert_ne!(state.group_name, group_name);
    }
    h.grammar
        .update(cx, |g, cx| g.set_group(ignored_idx, true, cx));

    let panel = cx.new(|cx| {
        SpellCheckerPanel::new(
            h.i18n_entity.clone(),
            h.spelling.clone(),
            h.grammar.clone(),
            cx,
        )
    });
    panel.update(cx, |p, cx| p.set_mode(CheckPanelMode::Grammar, cx));
    assert!(!panel.read_with(cx, |p, _| p.show_replace_all()));
    let w = h
        .grammar
        .update(cx, |g, cx| g.start_walk(0, &mut session, &i18n, cx));
    assert!(panel.read_with(cx, |p, _| p.show_grammar_cancel(&w)));
    let cancelled = h.grammar.update(cx, |g, cx| g.cancel_walk(&i18n, cx));
    assert!(cancelled.cancelled);
    assert!(!cancelled.walking);

    let w2 = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(panel.read_with(cx, |p, _| p.show_grammar_ignore_rule(&w2)));

    panel.update(cx, |p, cx| p.set_mode(CheckPanelMode::Spelling, cx));
    assert!(
        !h.grammar
            .read_with(cx, |g, _| g.walk_state(0, &i18n))
            .active
    );
}

// parity: GrammarUiTests::srtTagsAreLeftOut
#[gpui::test]
fn srt_tags_are_left_out(cx: &mut TestAppContext) {
    let dir = TempDir::new("srt-tags");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let text = r#"<font face="tomorow">I has a apple.</font> {see you tomorow}"#;
    let mut session = srt_session(text);
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Srt, true),
            false,
            &i18n,
            cx,
        );
    });
    let article = text.find("a apple").unwrap();
    let braced = text.rfind("tomorow").unwrap();
    let ranges = h
        .grammar
        .read_with(cx, |g, _| g.editor_mark_ranges_utf16(EditorRole::Text));
    assert!(ranges.contains(&(article..article + 1)));
    assert!(ranges.contains(&(braced..braced + 7)));
    let gt = text.find('>').unwrap();
    for r in &ranges {
        assert!(r.start > gt);
    }
    assert!(
        h.grammar
            .update(cx, |g, _| g.replace_editor_grammar(
                &mut session,
                EditorRole::Text,
                article,
                "an"
            ))
            .unwrap()
    );
    assert_eq!(
        line_text(&session, 0),
        r#"<font face="tomorow">I has an apple.</font> {see you tomorow}"#
    );
}

// parity: GrammarUiTests::sameTextInAnotherFormatIsCheckedAgain
#[gpui::test]
fn same_text_in_another_format_is_checked_again(cx: &mut TestAppContext) {
    let dir = TempDir::new("same-text-format");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let text = "<i>I has a apple.</i>";
    let article = text.find("a apple").unwrap();
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Srt, true),
            false,
            &i18n,
            cx,
        );
    });
    let after_srt = h.backend.checks_count();
    let mut ass = ass_session("", &dialogue(text, 1));
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(h.backend.checks_count() > after_srt);
    assert!(
        h.grammar
            .update(cx, |g, _| g.replace_editor_grammar(
                &mut ass,
                EditorRole::Text,
                article,
                "an"
            ))
            .unwrap()
    );
    assert_eq!(line_text(&ass, 0), "<i>I has an apple.</i>");
}

// parity: GrammarUiTests::walkReadsSkippedLinesInTurns
#[gpui::test]
fn walk_reads_skipped_lines_in_turns(cx: &mut TestAppContext) {
    let dir = TempDir::new("skipped-turns");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..3000 {
        events.push_str(&comment("I has a apple.", i));
    }
    events.push_str(&dialogue("I has a apple.", 2));
    let mut session = ass_session("", &events);

    let started = h
        .grammar
        .update(cx, |g, cx| g.start_walk(0, &mut session, &i18n, cx));
    assert_eq!(started.total, 3001);
    assert!(started.checked < 3000);
    let step1 = h
        .grammar
        .update(cx, |g, cx| g.step_walk(0, &mut session, &i18n, cx));
    assert!(step1.checked < 3000);
    let cancelled = h.grammar.update(cx, |g, cx| g.cancel_walk(&i18n, cx));
    assert!(cancelled.cancelled);

    let done = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(done.done);
    assert!(done.found);
    assert_eq!(done.line, 3001);
}

// parity: GrammarUiTests::outsizedLinesAreNotChecked
#[gpui::test]
fn outsized_lines_are_not_checked(cx: &mut TestAppContext) {
    let dir = TempDir::new("outsized");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let outsized = "I has a apple. ".repeat(300);
    let mut session = ass_session(
        "",
        &(dialogue(&outsized, 1) + &dialogue("I has a apple.", 2)),
    );
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(&outsized, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty())
    );

    let done = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(done.done);
    assert!(done.found);
    assert_eq!(done.line, 2);
}

// parity: GrammarUiTests::blankLinesDoNotHoldTheWalk
#[gpui::test]
fn blank_lines_do_not_hold_the_walk(cx: &mut TestAppContext) {
    let dir = TempDir::new("blank-lines");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let tags = format!("{{{}\\i}}", "\\b1".repeat(1364));
    let mut events = String::new();
    for _ in 0..300 {
        events.push_str(&dialogue(&tags, 1));
    }
    events.push_str(&dialogue("I has a apple.", 2));
    let mut session = ass_session("", &events);

    let done = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(done.done);
    assert_eq!(done.line, 301);
    assert_eq!(h.backend.checks_count(), 1);
}

// parity: GrammarUiTests::walkSelectsTheFindingsLine
#[gpui::test]
fn walk_selects_the_findings_line(cx: &mut TestAppContext) {
    let dir = TempDir::new("walk-selects");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..6 {
        events.push_str(&dialogue(
            if i == 4 {
                "I has a apple."
            } else {
                "This line is fine."
            },
            i + 1,
        ));
    }
    let mut session = ass_session("", &events);
    let ids_vec: Vec<_> = session.document().lines().map(|l| l.id).collect();
    session.set_selection(Selection {
        active: Some(ids_vec[0]),
        selected: [ids_vec[0], ids_vec[1], ids_vec[2]].into_iter().collect(),
        anchor: Some(ids_vec[0]),
        extent: Default::default(),
    });

    let done = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(done.found);
    assert_eq!(session.selection().active, Some(ids_vec[4]));
    assert_eq!(session.selection().selected.len(), 1);
    assert!(session.selection().selected.contains(&ids_vec[4]));

    assert!(session.edit_draft(
        ids_vec[4],
        &DraftChange {
            text: Some(b"I have an apple.".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft());
    assert_eq!(line_text(&session, 4), "I have an apple.");
    assert_eq!(line_text(&session, 0), "This line is fine.");
    assert_eq!(line_text(&session, 1), "This line is fine.");
}

// parity: GrammarUiTests::walkLeavesAnUncommittableDraft
#[gpui::test]
fn walk_leaves_an_uncommittable_draft(cx: &mut TestAppContext) {
    let dir = TempDir::new("walk-draft");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..6 {
        events.push_str(&dialogue(
            if i == 4 {
                "I has a apple."
            } else {
                "This line is fine."
            },
            i + 1,
        ));
    }
    let mut session = ass_session("", &events);
    let first = session.document().lines().next().unwrap().id;
    assert!(session.edit_draft(
        first,
        &DraftChange {
            text: Some(b"Not yet sent".to_vec()),
            start: Some(DocumentTime::from_microseconds(5_000_000)),
            ..DraftChange::default()
        }
    ));
    assert!(session.draft_problem().is_some());

    let done = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(done.found);
    assert_eq!(session.draft_line(), Some(first));
    assert_eq!(session.selection().active, Some(first));
}

// parity: GrammarUiTests::walkAddedWordNeverComesBack
#[gpui::test]
fn walk_added_word_never_comes_back(cx: &mut TestAppContext) {
    let dir = TempDir::new("walk-added-word");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..40 {
        events.push_str(&dialogue("We will go there tomorow.", i));
    }
    let mut session = ass_session("", &events);
    let state = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert!(state.found);
    assert!(state.word);
    assert_eq!(state.text, "tomorow");

    let after = h
        .grammar
        .update(cx, |g, cx| g.walk_add_word(&mut session, false, &i18n, cx));
    assert!(after.done);
    assert!(!after.found);
}

// parity: GrammarUiTests::restoredTextKeepsItsMarks
#[gpui::test]
fn restored_text_keeps_its_marks(cx: &mut TestAppContext) {
    let dir = TempDir::new("restored-marks");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let text = "I has a apple.";
    let article = text.find("a apple").unwrap();
    let ctx = ctx_for(text, SubtitleFormat::Ass, true);
    h.grammar.update(cx, |g, cx| {
        g.check_editor(EditorRole::Text, &ctx, false, &i18n, cx);
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_mark_ranges_utf16(EditorRole::Text))
            .contains(&(article..article + 1))
    );

    let other = "I has a apple. ".repeat(60);
    let stale_seq = h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(other.trim(), SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        )
    });
    h.grammar.update(cx, |g, cx| {
        g.check_editor(EditorRole::Text, &ctx, false, &i18n, cx);
    });
    let applied_stale = h.grammar.update(cx, |g, cx| {
        g.apply_deferred_editor_result(EditorRole::Text, stale_seq, &ctx, Vec::new(), cx)
    });
    assert!(!applied_stale);
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_mark_ranges_utf16(EditorRole::Text))
            .contains(&(article..article + 1))
    );
}

// parity: GrammarUiTests::walkSkipsDeletedLines
#[gpui::test]
fn walk_skips_deleted_lines(cx: &mut TestAppContext) {
    let dir = TempDir::new("walk-deleted");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut events = String::new();
    for i in 0..6 {
        events.push_str(&dialogue(
            if i == 1 || i == 3 {
                "I has a apple."
            } else {
                "This line is fine."
            },
            i + 1,
        ));
    }
    let mut session = ass_session("", &events);
    let mut state = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert_eq!(state.line, 2);

    let gone = session.document().lines().nth(3).unwrap().id;
    let mut touches = std::collections::BTreeSet::new();
    touches.insert(gone);
    let cmd = Command::new(
        b"Delete Lines".to_vec(),
        session.revision(),
        touches,
        false,
        move |doc| doc.remove_line(gone),
    );
    session.run(cmd).expect("delete line");
    assert_eq!(session.document().lines().count(), 5);

    state = h
        .grammar
        .update(cx, |g, cx| g.walk_ignore(&mut session, &i18n, cx));
    assert!(!state.found);
    let active = session.selection().active.expect("active");
    assert!(session.document().line(active).is_some());
}

// parity: GrammarUiTests::replacingTheLastFindingShowsIt
#[gpui::test]
fn replacing_the_last_finding_shows_it(cx: &mut TestAppContext) {
    let dir = TempDir::new("replace-last");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let mut session = ass_session("", &dialogue("I has a apple.", 1));
    let state = run_walk_to_done(cx, &h, 0, &mut session, &i18n);
    assert_eq!(state.rule, "AnA");
    let after = h
        .grammar
        .update(cx, |g, cx| g.walk_replace(&mut session, "an", &i18n, cx))
        .expect("replace last");
    assert!(!after.found);
    assert_eq!(line_text(&session, 0), "I has an apple.");
}

// parity: GrammarUiTests::gettingStartedTurnsItOn
#[gpui::test]
fn getting_started_turns_it_on(cx: &mut TestAppContext) {
    let dir = TempDir::new("getting-started");
    let h = start(cx, dir.path(), false);
    let i18n = I18n::bundled();

    let mut control = GettingStartedGrammarControl::new(GrammarDialect::Off);
    assert_eq!(control.option_count(), 5);
    assert_eq!(control.current_index(), 0);
    control.select_index(2);
    assert_eq!(control.current_index(), 2);
    assert_eq!(
        h.settings
            .read_with(cx, |s, _| s.integer(ids::GRAMMAR_LANGUAGE, WindowId(0))),
        0
    );

    cx.update(|cx| control.finish(&h.settings, cx));
    assert_eq!(
        h.settings
            .read_with(cx, |s, _| s.integer(ids::GRAMMAR_LANGUAGE, WindowId(0))),
        2
    );
    assert!(h.grammar.read_with(cx, |g, _| g.grammar_on()));
    let text = "I has a apple.";
    let article = text.find("a apple").unwrap();
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_mark_ranges_utf16(EditorRole::Text))
            .contains(&(article..article + 1))
    );
}

// parity: GrammarUiTests::turningItOffEndsTheHelper
#[gpui::test]
fn turning_it_off_ends_the_helper(cx: &mut TestAppContext) {
    let dir = TempDir::new("turn-off-ends");
    let h = start(cx, dir.path(), false);
    grammar_on(cx, &h, 1);
    let i18n = I18n::bundled();

    let text = "I has a apple.";
    h.grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for(text, SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(
        !h.grammar
            .read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty())
    );
    assert!(h.grammar.read_with(cx, |g, _| g.is_helper_running()));

    grammar_on(cx, &h, 0);
    assert!(
        h.grammar
            .read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty())
    );
    assert!(!h.grammar.read_with(cx, |g, _| g.is_helper_running()));
    assert!(!h.grammar.read_with(cx, |g, _| g.grammar_on()));
}

#[gpui::test]
fn live_harper_backend_smoke_when_available(cx: &mut TestAppContext) {
    let harper = std::env::var_os("HIKARI_HARPER_LS")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            let p =
                PathBuf::from("/home/altq/Work/harper31-cmakefetch.g3P1/harper-ls-3.1.0/harper-ls");
            p.is_file().then_some(p)
        });
    let Some(program) = harper else {
        return;
    };
    let dir = TempDir::new("live-harper");
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::for_build(false)));
    let backend = Arc::new(HarperGrammarBackend::new(
        program,
        dir.path().join("Harper"),
    ));
    let g_settings = settings.clone();
    let grammar = cx.new(|cx| {
        GrammarServiceEntity::new(
            g_settings,
            None,
            None,
            dir.path().join("Harper"),
            backend,
            cx,
        )
    });
    settings.update(cx, |s, cx| {
        let _ = s.set(ids::GRAMMAR_LANGUAGE, 1, cx);
    });
    let i18n = I18n::bundled();
    grammar.update(cx, |g, cx| {
        g.check_editor(
            EditorRole::Text,
            &ctx_for("I has a apple.", SubtitleFormat::Ass, true),
            false,
            &i18n,
            cx,
        );
    });
    assert!(!grammar.read_with(cx, |g, _| g.editor_marks(EditorRole::Text).is_empty()));
    settings.update(cx, |s, cx| {
        let _ = s.set(ids::GRAMMAR_LANGUAGE, 0, cx);
    });
    assert!(!grammar.read_with(cx, |g, _| g.is_helper_running()));
}
