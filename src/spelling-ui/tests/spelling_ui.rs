#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{AppContext as _, Entity, TestAppContext};
use hikari_ass::load_ass;
use hikari_document::{DocumentSession, DraftChange, Selection};
use hikari_i18n::I18n;
use hikari_settings::{
    Defaults, MemoryStorage, SettingValue, SettingsStorage, WindowId, find_setting, ids,
};
use hikari_shell::{I18nEntity, I18nHandle, SettingsEntity, SettingsHandle};
use hikari_spelling::{SpellStatus, WordTier, fake::FakeSpelling};
use hikari_spelling_ui::{
    EditorSpellContext, SPELLCHECKER_PANEL_NAME, SPELLING_SETTINGS_PAGE_ID, SpellingServiceEntity,
    SpellingUiEvent, is_spelling_ui_registered,
};
use hikari_subtitle::SubtitleFormat;
use hikari_task_pool::TaskPool;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-spelling-ui-{tag}-{}-{n}",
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

fn ass_session(events: &str) -> DocumentSession {
    let raw = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    let doc = hikari_subtitle::Document::new(load_ass(raw.as_bytes()).document);
    let first = doc.lines().next().map(|l| l.id);
    let mut session = DocumentSession::new(doc, false);
    if let Some(first) = first {
        session.set_selection(Selection::single(first));
    }
    session
}

fn setup_spelling(
    cx: &mut TestAppContext,
    folders: Vec<PathBuf>,
    with_backend: bool,
) -> (Entity<SettingsEntity>, Entity<SpellingServiceEntity>) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::for_build(false)));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.update(|cx| {
        cx.set_global(SettingsHandle(settings.clone()));
        cx.set_global(I18nHandle(i18n));
    });
    let pool = Arc::new(TaskPool::new(2));
    let loader = with_backend.then(|| FakeSpelling::loader(None));
    let settings_clone = settings.clone();
    let entity = cx.new(|cx| SpellingServiceEntity::new(settings_clone, folders, loader, pool, cx));
    (settings, entity)
}

fn line_text(session: &DocumentSession, row: usize) -> String {
    let line = session.document().lines().nth(row).expect("line");
    String::from_utf8_lossy(&line.text).into_owned()
}

fn ass_ctx(text: &str, show_tags: bool) -> EditorSpellContext {
    EditorSpellContext {
        raw_text: text.to_owned(),
        format: SubtitleFormat::Ass,
        show_tags,
        is_comment: false,
        effect: String::new(),
    }
}

// parity: SettingsApplyTests::checkSpellingFollowsARowResetResetAllAndAnOutsideWrite
#[gpui::test]
fn check_spelling_follows_a_row_reset_reset_all_and_an_outside_write(cx: &mut TestAppContext) {
    let dir = TempDir::new("settings-reset");
    write_dic(&dir.path().join("Dictionary"), "en_US", &["Hi", "there"]);
    let (settings, spelling) = setup_spelling(cx, vec![dir.path().join("Dictionary")], true);

    let ctx = ass_ctx("Hi {there", true);
    let has_marks = |cx: &mut TestAppContext| {
        !spelling
            .read_with(cx, |s, _| s.editor_marks_utf16(&ctx))
            .is_empty()
    };

    assert!(has_marks(cx));

    spelling.update(cx, |s, cx| s.set_spelling_on(false, cx));
    assert!(!has_marks(cx));

    settings.update(cx, |s, cx| s.reset(ids::EDITOR_SPELLCHECKER, cx));
    assert!(has_marks(cx));

    settings.update(cx, |s, cx| {
        let _ = s.set(ids::EDITOR_SPELLCHECKER, false, cx);
    });
    assert!(!has_marks(cx));

    spelling.update(cx, |s, cx| {
        s.apply_settings_batch(&BTreeMap::new(), true, cx);
    });
    assert!(has_marks(cx));
}

// parity: SettingsApplyTests::spellingSideEffectsFollowEveryWritePath
#[gpui::test]
fn spelling_side_effects_follow_every_write_path(cx: &mut TestAppContext) {
    let dir = TempDir::new("settings-side-effects");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello"]);
    write_dic(&dict, "pl_PL", &["Czesc"]);
    let (settings, spelling) = setup_spelling(cx, vec![dict], true);

    let changed = Arc::new(AtomicUsize::new(0));
    let restarted = Arc::new(AtomicUsize::new(0));
    let c1 = Arc::clone(&changed);
    let r1 = Arc::clone(&restarted);
    let _sub = cx.update(|cx| {
        cx.subscribe(
            &spelling,
            move |_, event: &SpellingUiEvent, _| match event {
                SpellingUiEvent::SpellingChanged => {
                    c1.fetch_add(1, Ordering::SeqCst);
                }
                SpellingUiEvent::SpellCheckerRestarted => {
                    r1.fetch_add(1, Ordering::SeqCst);
                }
                SpellingUiEvent::DictionaryMissingLogged(_) => {}
            },
        )
    });

    settings.update(cx, |s, cx| {
        let _ = s.set(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, true, cx);
    });
    assert_eq!(changed.load(Ordering::SeqCst), 1);

    settings.update(cx, |s, cx| {
        s.reset(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, cx);
    });
    assert_eq!(changed.load(Ordering::SeqCst), 2);

    settings.update(cx, |s, cx| {
        let _ = s.set(ids::EDITOR_DICTIONARY_LANGUAGE, "pl_PL", cx);
    });
    assert_eq!(restarted.load(Ordering::SeqCst), 1);
    assert!(changed.load(Ordering::SeqCst) > 2);

    settings.update(cx, |s, cx| s.reset(ids::EDITOR_DICTIONARY_LANGUAGE, cx));
    assert_eq!(restarted.load(Ordering::SeqCst), 2);
}

// parity: SettingsApplyTests::choosingTheSameDictionaryAgainRestartsSpelling
#[gpui::test]
fn choosing_the_same_dictionary_again_restarts_spelling(cx: &mut TestAppContext) {
    let dir = TempDir::new("same-dict");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello"]);
    let (settings, spelling) = setup_spelling(cx, vec![dict], true);

    let changed = Arc::new(AtomicUsize::new(0));
    let restarted = Arc::new(AtomicUsize::new(0));
    let c1 = Arc::clone(&changed);
    let r1 = Arc::clone(&restarted);
    let _sub = cx.update(|cx| {
        cx.subscribe(
            &spelling,
            move |_, event: &SpellingUiEvent, _| match event {
                SpellingUiEvent::SpellingChanged => {
                    c1.fetch_add(1, Ordering::SeqCst);
                }
                SpellingUiEvent::SpellCheckerRestarted => {
                    r1.fetch_add(1, Ordering::SeqCst);
                }
                SpellingUiEvent::DictionaryMissingLogged(_) => {}
            },
        )
    });

    let current = settings.read_with(cx, |s, _| {
        s.text(ids::EDITOR_DICTIONARY_LANGUAGE, WindowId(0))
    });
    spelling.update(cx, |s, cx| s.set_dictionary_language(&current, cx));
    assert_eq!(restarted.load(Ordering::SeqCst), 1);
    assert_eq!(changed.load(Ordering::SeqCst), 1);
}

// parity: SettingsApplyTests::checkSpellingTurnedOnRightAfterAFailedStartStaysOn
#[gpui::test]
fn check_spelling_turned_on_right_after_a_failed_start_stays_on(cx: &mut TestAppContext) {
    let dir = TempDir::new("failed-start");
    let (_, spelling) = setup_spelling(cx, vec![dir.path().join("EmptyDict")], true);

    let stale_token = spelling.read_with(cx, |s, _| s.start_token());
    let changed = Arc::new(AtomicUsize::new(0));
    let c1 = Arc::clone(&changed);
    let _sub = cx.update(|cx| {
        cx.subscribe(&spelling, move |_, event: &SpellingUiEvent, _| {
            if matches!(event, SpellingUiEvent::SpellingChanged) {
                c1.fetch_add(1, Ordering::SeqCst);
            }
        })
    });

    spelling.update(cx, |s, cx| s.set_spelling_on(true, cx));
    let i18n = I18n::bundled();
    spelling.update(cx, |s, cx| {
        s.finish_deferred_start(stale_token, SpellStatus::LoadFailed, &i18n, cx);
    });

    assert!(changed.load(Ordering::SeqCst) >= 1);
    assert!(spelling.read_with(cx, |s, _| s.spelling_on()));
}

// parity: ShellTest::spellCheckerWindowAndEditorMarks
#[gpui::test]
fn spell_checker_window_and_editor_marks(cx: &mut TestAppContext) {
    let dir = TempDir::new("window-marks");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "world", "The", "text", "good"]);
    let (_, spelling) = setup_spelling(cx, vec![dict], true);
    let i18n = I18n::bundled();

    let mut session = ass_session(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Teh {\\i1}text\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,good}\n",
    );

    let m0 = spelling.read_with(cx, |s, _| {
        s.grid_mark_pairs(&line_text(&session, 0), SubtitleFormat::Ass)
    });
    let m1 = spelling.read_with(cx, |s, _| {
        s.grid_mark_pairs(&line_text(&session, 1), SubtitleFormat::Ass)
    });
    let m2 = spelling.read_with(cx, |s, _| {
        s.grid_mark_pairs(&line_text(&session, 2), SubtitleFormat::Ass)
    });
    assert_eq!(m0, vec![(6, 10)]);
    assert_eq!(m1, vec![(0, 2)]);
    assert_eq!(m2, vec![(4, 4)]);

    let ed_marks = spelling.read_with(cx, |s, _| {
        s.editor_marks_utf16(&ass_ctx(&line_text(&session, 0), false))
    });
    assert_eq!(ed_marks, vec![6..11]);

    let state = spelling.update(cx, |s, cx| s.start_walk(1, &mut session, false, &i18n, cx));
    let cur = state.current.as_ref().expect("first misspell");
    assert_eq!(cur.word, "wrold");
    assert_eq!(cur.suggestions.first().map(String::as_str), Some("world"));
    assert_eq!(state.shown_selection_utf16, Some(6..11));

    let id0 = session.document().lines().next().unwrap().id;
    let id1 = session.document().lines().nth(1).unwrap().id;
    assert_eq!(
        spelling.read_with(cx, |s, _| s.current_walk_mark_for_line(id0, &session)),
        Some((6, 10))
    );
    assert_eq!(
        spelling.read_with(cx, |s, _| s.current_walk_mark_for_line(id1, &session)),
        None
    );

    let state = spelling
        .update(cx, |s, cx| {
            s.walk_replace(1, &mut session, "world", false, &i18n, cx)
        })
        .expect("replace");
    assert_eq!(
        session.history_steps().last().map(|h| h.name.as_slice()),
        Some(b"Correcting spelling errors".as_slice())
    );
    assert_eq!(line_text(&session, 0), "Hello world");
    assert_eq!(state.current.as_ref().unwrap().word, "Teh");
    assert_eq!(session.selection().active, Some(id1));
    assert_eq!(state.shown_selection_utf16, Some(0..3));
    assert_eq!(state.status_line, "Line 2 of 3 · 2 found so far");

    let state = spelling.update(cx, |s, cx| s.walk_ignore(1, &mut session, false, &i18n, cx));
    assert!(state.current.is_none());
    assert_eq!(state.empty_heading, "No more spelling mistakes");
    assert_eq!(
        state.empty_detail,
        "3 lines checked · 1 word replaced, 1 ignored"
    );
    assert_eq!(state.empty_action, "Check again");

    let comment_ctx = EditorSpellContext {
        raw_text: "Hello wrold".to_owned(),
        format: SubtitleFormat::Ass,
        show_tags: true,
        is_comment: true,
        effect: String::new(),
    };
    assert_eq!(comment_ctx.text_state(), 1);
    assert!(
        spelling
            .read_with(cx, |s, _| s.editor_marks_utf16(&comment_ctx))
            .is_empty()
    );
    let code_ctx = EditorSpellContext {
        effect: "code".to_owned(),
        ..comment_ctx
    };
    assert_eq!(code_ctx.text_state(), 3);
    assert!(
        spelling
            .read_with(cx, |s, _| s.editor_marks_utf16(&code_ctx))
            .is_empty()
    );
}

// parity: ShellTest::spellingStartsOnceAndLogsMissingDictionaries
#[gpui::test]
fn spelling_starts_once_and_logs_missing_dictionaries(cx: &mut TestAppContext) {
    let dir = TempDir::new("starts-once");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "world"]);
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::for_build(false)));
    settings.update(cx, |s, cx| {
        let _ = s.set(ids::EDITOR_SPELLCHECKER, false, cx);
    });
    let pool = Arc::new(TaskPool::new(2));
    let s_clone = settings.clone();
    let spelling = cx.new(|cx| {
        SpellingServiceEntity::new(
            s_clone,
            vec![dict],
            Some(FakeSpelling::loader(None)),
            pool,
            cx,
        )
    });
    let i18n = I18n::bundled();

    assert!(
        spelling
            .read_with(cx, |s, _| s.grid_mark_pairs("wrold", SubtitleFormat::Ass))
            .is_empty()
    );
    let view = spelling.read_with(cx, |s, _| {
        s.walk_view_state(None, true, false, false, &i18n)
    });
    assert_eq!(view.empty_heading, "Spell checking is turned off.");
    assert_eq!(view.empty_action, "Open Settings…");
    assert!(!view.show_no_dictionary_mark);

    spelling.update(cx, |s, cx| s.set_spelling_on(true, cx));
    assert_eq!(
        spelling.read_with(cx, |s, _| s.grid_mark_pairs("wrold", SubtitleFormat::Ass)),
        vec![(0, 4)]
    );
    spelling.update(cx, |s, cx| s.set_dictionary_language("en_US", cx));
    assert_eq!(
        spelling.read_with(cx, |s, _| s.grid_mark_pairs("wrold", SubtitleFormat::Ass)),
        vec![(0, 4)]
    );

    let empty = TempDir::new("empty-dicts");
    let (_, missing_spelling) = setup_spelling(cx, vec![empty.path().join("Dictionary")], true);
    let logs = missing_spelling.read_with(cx, |s, _| s.missing_dictionary_logs().to_vec());
    assert_eq!(logs.len(), 1);
    assert!(logs[0].starts_with("Spellchecker: No dictionary files were found in the “"));
    #[cfg(not(windows))]
    assert!(!logs[0].contains('\\'));
    assert!(!missing_spelling.read_with(cx, |s, _| s.spelling_on()));
}

// parity: ShellTest::spellingWithoutBackendAndBundledDictionaries
#[gpui::test]
fn spelling_without_backend_and_bundled_dictionaries(cx: &mut TestAppContext) {
    let dir = TempDir::new("no-backend");
    let (_, no_backend) = setup_spelling(cx, vec![dir.path().join("Dictionary")], false);
    assert_eq!(
        no_backend.read_with(cx, |s, _| s.grid_mark_pairs("wrold}", SubtitleFormat::Ass)),
        vec![(5, 5)]
    );
    assert!(
        no_backend
            .read_with(cx, |s, _| s.missing_dictionary_logs().to_vec())
            .is_empty()
    );
    assert!(no_backend.read_with(cx, |s, _| s.spelling_on()));

    let user = TempDir::new("user-folder");
    let bundled = TempDir::new("bundled-folder");
    write_dic(
        &bundled.path().join("Dictionary"),
        "en_US",
        &["Hello", "world"],
    );
    let (_, layered) = setup_spelling(
        cx,
        vec![
            user.path().join("Dictionary"),
            bundled.path().join("Dictionary"),
        ],
        true,
    );
    assert_eq!(
        layered.read_with(cx, |s, _| s.grid_mark_pairs("wrold}", SubtitleFormat::Ass)),
        vec![(5, 5), (0, 4)]
    );
    assert!(layered.update(cx, |s, cx| s.add_word("wrold", WordTier::Mine, cx)));
    assert!(user.path().join("Dictionary/UserDic.udic").is_file());
    assert!(!bundled.path().join("Dictionary/UserDic.udic").exists());
    assert_eq!(
        layered.read_with(cx, |s, _| s.grid_mark_pairs("wrold}", SubtitleFormat::Ass)),
        vec![(5, 5)]
    );
}

// parity: ShellTest::spellCheckerActionsAfterEditorTyping
#[gpui::test]
fn spell_checker_actions_after_editor_typing(cx: &mut TestAppContext) {
    let dir = TempDir::new("editor-typing");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "world"]);
    let (_, spelling) = setup_spelling(cx, vec![dict], true);
    let i18n = I18n::bundled();

    let mut session =
        ass_session("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold\n");
    let id0 = session.document().lines().next().unwrap().id;
    let state = spelling.update(cx, |s, cx| s.start_walk(1, &mut session, true, &i18n, cx));
    assert_eq!(state.current.as_ref().unwrap().word, "wrold");

    let steps = session.history_size();
    assert!(session.edit_draft(
        id0,
        &DraftChange {
            text: Some(b"Helo wrold".to_vec()),
            ..DraftChange::default()
        }
    ));
    let state = spelling
        .update(cx, |s, cx| {
            s.walk_replace(1, &mut session, "world", true, &i18n, cx)
        })
        .expect("restarted on typing");
    assert!(state.restarted);
    assert_eq!(state.current.as_ref().unwrap().word, "Helo");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(session.history_steps().last().unwrap().name, b"Edit Line");
    assert_eq!(line_text(&session, 0), "Helo wrold");

    let empty = spelling
        .update(cx, |s, cx| {
            s.walk_replace(1, &mut session, "", true, &i18n, cx)
        })
        .expect("empty replacement");
    assert!(empty.unchanged);
    assert_eq!(empty.current.as_ref().unwrap().word, "Helo");

    let after = spelling
        .update(cx, |s, cx| {
            s.walk_replace(1, &mut session, "Hello", true, &i18n, cx)
        })
        .expect("replace Helo");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting spelling errors"
    );
    assert_eq!(after.current.as_ref().unwrap().word, "wrold");
}

// parity: ShellTest::spellCheckerSuggestionDoubleClickAfterEditorTyping
#[gpui::test]
fn spell_checker_suggestion_double_click_after_editor_typing(cx: &mut TestAppContext) {
    let dir = TempDir::new("dblclick-typing");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "world"]);
    let (_, spelling) = setup_spelling(cx, vec![dict], true);
    let i18n = I18n::bundled();

    let mut session =
        ass_session("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold\n");
    let id0 = session.document().lines().next().unwrap().id;
    let state = spelling.update(cx, |s, cx| s.start_walk(1, &mut session, true, &i18n, cx));
    assert_eq!(state.current.as_ref().unwrap().word, "wrold");
    assert_eq!(
        state
            .current
            .as_ref()
            .unwrap()
            .suggestions
            .first()
            .map(String::as_str),
        Some("world")
    );

    assert!(session.edit_draft(
        id0,
        &DraftChange {
            text: Some(b"Helo wrold".to_vec()),
            ..DraftChange::default()
        }
    ));
    let state = spelling
        .update(cx, |s, cx| {
            s.walk_replace(1, &mut session, "world", true, &i18n, cx)
        })
        .expect("restarted instead of corrupting");
    assert!(state.restarted);
    assert_eq!(state.current.as_ref().unwrap().word, "Helo");
    assert_eq!(line_text(&session, 0), "Helo wrold");
    assert_eq!(session.history_steps().last().unwrap().name, b"Edit Line");
}

// parity: ShellTest::spellCheckerPanelStatesAndAddedWords
#[gpui::test]
fn spell_checker_panel_states_and_added_words(cx: &mut TestAppContext) {
    let dir = TempDir::new("panel-states");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "good"]);
    let (_, spelling) = setup_spelling(cx, vec![dict.clone()], true);
    let i18n = I18n::bundled();

    let mut session =
        ass_session("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold good\n");
    let state = spelling.update(cx, |s, cx| s.start_walk(1, &mut session, true, &i18n, cx));
    assert_eq!(state.current.as_ref().unwrap().word, "wrold");
    assert_eq!(state.line_number, 1);

    let (added, state) = spelling.update(cx, |s, cx| {
        s.walk_add_word(1, &mut session, WordTier::Mine, true, &i18n, cx)
    });
    assert!(added);
    assert!(state.current.is_none());
    assert_eq!(state.empty_heading, "No more spelling mistakes");
    assert_eq!(state.empty_action, "Check again");
    assert!(
        spelling
            .read_with(cx, |s, _| s.added_words())
            .contains(&"wrold".to_owned())
    );

    let mut dlg = hikari_spelling_ui::AddedWordsDialogState::default();
    dlg.open_with_words(spelling.read_with(cx, |s, _| s.added_words()));
    assert_eq!(dlg.filtered_words(), vec!["wrold"]);
    dlg.selected = vec!["wrold".to_owned()];
    assert_eq!(dlg.remove_button_label(&i18n), "Remove 1 word");

    assert!(spelling.update(cx, |s, cx| s.remove_words(&dlg.selected, cx)));
    assert!(
        !spelling
            .read_with(cx, |s, _| s.added_words())
            .contains(&"wrold".to_owned())
    );

    let state = spelling.update(cx, |s, cx| s.start_walk(1, &mut session, true, &i18n, cx));
    assert_eq!(state.current.as_ref().unwrap().word, "wrold");

    let bare = TempDir::new("bare-dict");
    let (_, bare_spelling) = setup_spelling(cx, vec![bare.path().join("Dictionary")], true);
    bare_spelling.update(cx, |s, cx| s.set_spelling_on(true, cx));
    let view = bare_spelling.read_with(cx, |s, _| {
        s.walk_view_state(Some(&session), true, false, false, &i18n)
    });
    assert!(view.show_no_dictionary_mark);
    assert!(view.empty_detail.contains("Dictionary"));
    assert_eq!(view.empty_action, "Open Settings…");

    write_dic(&bare.path().join("Dictionary"), "pl_PL", &["Czesc"]);
    let view_choose = bare_spelling.read_with(cx, |s, _| {
        s.walk_view_state(Some(&session), true, false, false, &i18n)
    });
    assert_eq!(view_choose.empty_action, "Choose a language…");
}

#[gpui::test]
fn editor_spelling_menu_and_double_click(cx: &mut TestAppContext) {
    let dir = TempDir::new("editor-menu");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "world", "The"]);
    let (_, spelling) = setup_spelling(cx, vec![dict], true);
    let i18n = I18n::bundled();

    let mut session =
        ass_session("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold Teh\n");
    let menu = spelling
        .read_with(cx, |s, _| {
            s.editor_misspell_at(&ass_ctx(&line_text(&session, 0), true), 7, &i18n)
        })
        .expect("misspell at wrold");
    assert_eq!(menu.word, "wrold");
    assert_eq!(menu.suggestions.first().map(String::as_str), Some("world"));
    assert_eq!(menu.add_actions.len(), 1);
    assert_eq!(menu.add_actions[0].label, "Add “wrold” to dictionary");

    let replaced = spelling
        .read_with(cx, |s, _| {
            s.replace_in_editor_session(&mut session, menu.raw_range_bytes.clone(), "world")
        })
        .expect("replace");
    assert!(replaced);
    assert_eq!(line_text(&session, 0), "Hello world Teh");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting spelling errors in the text field"
    );

    let dbl = spelling
        .read_with(cx, |s, _| {
            s.editor_misspell_at(&ass_ctx(&line_text(&session, 0), true), 13, &i18n)
        })
        .expect("misspell at Teh");
    assert_eq!(dbl.suggestions.first().map(String::as_str), Some("The"));
    let replaced2 = spelling
        .read_with(cx, |s, _| {
            s.replace_in_editor_session(&mut session, dbl.raw_range_bytes.clone(), "The")
        })
        .expect("replace Teh");
    assert!(replaced2);
    assert_eq!(line_text(&session, 0), "Hello world The");
}

// parity: ShellTest::multilingualSpellingMarksOnlyRealMisspellings
#[gpui::test]
fn multilingual_spelling_marks_only_real_misspellings(cx: &mut TestAppContext) {
    let dir = TempDir::new("multilingual");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "world"]);
    write_dic(&dict, "ko_KR", &["안녕하세요"]);
    write_dic(&dict, "ta_IN", &["வணக்கம்"]);
    let (_, spelling) = setup_spelling(cx, vec![dict], true);

    let mixed = "Hello 안녕하세요 வணக்கம் wrold";
    let marks = spelling.read_with(cx, |s, _| s.raw_marks(mixed, SubtitleFormat::Ass));
    assert_eq!(marks.len(), 1);
    assert_eq!(&mixed[marks[0].range.clone()], "wrold");
}

#[gpui::test]
fn multi_window_project_dictionary_and_registration(cx: &mut TestAppContext) {
    let dir = TempDir::new("multi-win");
    let dict = dir.path().join("Dictionary");
    write_dic(&dict, "en_US", &["Hello", "color"]);
    write_dic(&dict, "en_GB", &["Hello", "colour"]);
    let (settings, spelling) = setup_spelling(cx, vec![dict], true);
    let i18n = I18n::bundled();

    let mut british_proj = MemoryStorage::default();
    british_proj.write(
        find_setting(ids::EDITOR_DICTIONARY_LANGUAGE).unwrap(),
        SettingValue::Text("en_GB".to_owned()),
    );
    settings.update(cx, |s, cx| {
        s.open_window(WindowId(1), Some(british_proj), true, cx);
    });
    spelling.update(cx, |s, cx| s.set_active_window(WindowId(1), cx));
    assert_eq!(
        spelling.read_with(cx, |s, _| s.dictionary_language().to_owned()),
        "en_GB"
    );
    let gb_sugg = spelling
        .read_with(cx, |s, _| {
            s.editor_misspell_at(&ass_ctx("Hello colr", true), 7, &i18n)
        })
        .unwrap();
    assert_eq!(
        gb_sugg.suggestions.first().map(String::as_str),
        Some("colour")
    );

    spelling.update(cx, |s, cx| s.set_active_window(WindowId(0), cx));
    assert_eq!(
        spelling.read_with(cx, |s, _| s.dictionary_language().to_owned()),
        "en_US"
    );
    let us_sugg = spelling
        .read_with(cx, |s, _| {
            s.editor_misspell_at(&ass_ctx("Hello colr", true), 7, &i18n)
        })
        .unwrap();
    assert_eq!(
        us_sugg.suggestions.first().map(String::as_str),
        Some("color")
    );

    let _ = (
        SPELLCHECKER_PANEL_NAME,
        SPELLING_SETTINGS_PAGE_ID,
        is_spelling_ui_registered,
    );
}
