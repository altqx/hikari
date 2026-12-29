use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity, Global};
use hikari_seams::SpellWordTier;
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveDocumentChanged, ProjectChanged, ProjectsHandle, WindowGrammar, WindowSpelling,
    WorkspaceHandle, grammar_changed, is_shell_window_open, spelling_changed, window_project,
};
use hikari_spelling::{WalkOptions, WordTier};

use crate::controller::{SpellingServiceEntity, SpellingServiceHandle, SpellingUiEvent};
use crate::grammar::{GrammarServiceEntity, GrammarUiEvent};
use crate::panel::post_rule_group_off;

const FIRST_WINDOW: WindowId = WindowId(0);

#[derive(Default)]
struct WindowServices(HashMap<WindowId, Entity<SpellingServiceEntity>>);

impl Global for WindowServices {}

/// The spelling service of a shell window: it checks with that window's settings and project.
pub fn window_spelling_service(window: WindowId, cx: &mut App) -> Entity<SpellingServiceEntity> {
    let first = cx.global::<SpellingServiceHandle>().0.clone();
    if window == FIRST_WINDOW {
        return first;
    }
    if let Some(known) = cx.default_global::<WindowServices>().0.get(&window) {
        return known.clone();
    }
    let parts = first.read(cx).parts();
    let service = cx.new(|cx| SpellingServiceEntity::for_window(parts, window, cx));
    let root = window_project(window, cx).map(|project| project.root);
    service.update(cx, |s, cx| s.set_project_root(root, cx));
    watch(&service, cx);
    cx.default_global::<WindowServices>()
        .0
        .insert(window, service.clone());
    service
}

/// The options the active window checks a file with.
pub(crate) fn active_walk_options(cx: &App) -> WalkOptions {
    let window = active_window(cx);
    let service = if window == FIRST_WINDOW {
        cx.try_global::<SpellingServiceHandle>().map(|h| &h.0)
    } else {
        cx.try_global::<WindowServices>()
            .and_then(|services| services.0.get(&window))
    };
    service
        .map(|service| service.read(cx).walk_options())
        .unwrap_or_default()
}

fn open_services(cx: &mut App) -> Vec<Entity<SpellingServiceEntity>> {
    let first = cx.global::<SpellingServiceHandle>().0.clone();
    let others = cx.default_global::<WindowServices>().0.values().cloned();
    std::iter::once(first).chain(others).collect()
}

/// Runs `prepare` on the dictionary folders in the background, then loads the dictionary of every
/// window. Until then no window reads or writes them.
pub fn load_dictionaries(prepare: impl FnOnce() + Send + 'static, cx: &mut App) {
    let prepared = cx.background_spawn(async move { prepare() });
    cx.spawn(async move |cx| {
        prepared.await;
        cx.update(|cx| {
            for service in open_services(cx) {
                service.update(cx, |s, cx| s.files_ready(cx));
            }
        });
    })
    .detach();
}

fn watch(service: &Entity<SpellingServiceEntity>, cx: &mut App) {
    cx.subscribe(
        service,
        |service, event: &SpellingUiEvent, cx| match event {
            SpellingUiEvent::WordsChanged(tier) => reload_other_windows(&service, *tier, cx),
            SpellingUiEvent::SpellingChanged => spelling_changed(cx),
            _ => {}
        },
    )
    .detach();
}

fn reload_other_windows(changed: &Entity<SpellingServiceEntity>, tier: WordTier, cx: &mut App) {
    let root = changed.read(cx).project_root().map(ToOwned::to_owned);
    for service in open_services(cx) {
        let uses_the_words =
            tier == WordTier::Mine || service.read(cx).project_root() == root.as_deref();
        if service != *changed && uses_the_words {
            service.update(cx, |s, cx| s.reload_words(cx));
        }
    }
}

fn active_window(cx: &App) -> WindowId {
    cx.try_global::<WorkspaceHandle>()
        .map_or(FIRST_WINDOW, |h| h.0.read(cx).active_window())
}

fn grammar_follows(grammar: &Entity<GrammarServiceEntity>, window: WindowId, cx: &mut App) {
    let spelling = window_spelling_service(window, cx);
    let root = window_project(window, cx).map(|p| p.root);
    grammar.update(cx, |g, cx| {
        g.follow_window(window, Some(spelling), root, cx)
    });
}

/// Gives each shell window its own spelling, and grammar that of the active one.
pub(crate) fn install_window_spelling(
    first: &Entity<SpellingServiceEntity>,
    grammar: &Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    if !cx.has_global::<SpellingServiceHandle>() || cx.has_global::<WindowSpelling>() {
        return;
    }
    watch(first, cx);
    cx.set_global(WindowSpelling::new(
        Rc::new(|window, cx| {
            window_spelling_service(window, cx)
                .read(cx)
                .service_adapter()
        }),
        Rc::new(|window, word, tier, cx| {
            let tier = match tier {
                SpellWordTier::User => WordTier::Mine,
                SpellWordTier::Project => WordTier::Project,
            };
            window_spelling_service(window, cx).update(cx, |s, cx| s.add_word(word, tier, cx))
        }),
    ));
    install_line_grammar(grammar, cx);
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let grammar = grammar.clone();
        cx.subscribe(&projects, move |_, event: &ProjectChanged, cx| {
            let root = window_project(event.window, cx).map(|p| p.root);
            window_spelling_service(event.window, cx)
                .update(cx, |s, cx| s.set_project_root(root, cx));
            if event.window == active_window(cx) {
                grammar_follows(&grammar, event.window, cx);
            }
        })
        .detach();
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        let grammar = grammar.clone();
        cx.subscribe(&workspace, move |_, _: &ActiveDocumentChanged, cx| {
            let window = active_window(cx);
            if grammar.read(cx).window() != window {
                grammar_follows(&grammar, window, cx);
            }
        })
        .detach();
    }
    cx.on_window_closed(|cx, _| {
        cx.defer(|cx| {
            let mut services = std::mem::take(&mut cx.default_global::<WindowServices>().0);
            services.retain(|&window, _| is_shell_window_open(window, cx));
            cx.default_global::<WindowServices>().0 = services;
        });
    })
    .detach();
}

fn install_line_grammar(grammar: &Entity<GrammarServiceEntity>, cx: &mut App) {
    cx.subscribe(grammar, |_, event: &GrammarUiEvent, cx| {
        if *event == GrammarUiEvent::MarksChanged {
            grammar_changed(cx);
        }
    })
    .detach();
    let (line, ignore) = (grammar.clone(), grammar.clone());
    cx.set_global(WindowGrammar::new(
        Rc::new(move |window, raw, format, cx| {
            line.update(cx, |g, cx| g.line_marks(window, raw, format, cx))
        }),
        Rc::new(move |group, cx| {
            ignore.update(cx, |g, cx| g.set_group(group, false, cx));
            post_rule_group_off(group, &ignore, cx);
        }),
    ));
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gpui::TestAppContext;
    use hikari_ass::load_ass;
    use hikari_document::{DocumentSession, DraftChange};
    use hikari_i18n::I18n;
    use hikari_settings::{Defaults, ids};
    use hikari_shell::{
        OpenProject, ProjectsEntity, SettingsEntity, WorkspaceEntity, add_spelling_word,
        window_spell_checker,
    };
    use hikari_spelling::fake::FakeSpelling;
    use hikari_task_pool::TaskPool;

    use super::*;
    use crate::controller::WalkOp;
    use crate::grammar::HarperGrammarBackend;
    use crate::panel::found_in_line;

    const SECOND_WINDOW: WindowId = WindowId(1);

    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hk-window-{test}-{}", std::process::id()));
            for part in ["dictionaries", "a/.hikari", "b"] {
                std::fs::create_dir_all(path.join(part)).unwrap();
            }
            std::fs::write(path.join("dictionaries/en_US.aff"), "SET UTF-8\n").unwrap();
            std::fs::write(path.join("dictionaries/en_US.dic"), "1\nfine\n").unwrap();
            Self(path)
        }

        fn write_words(&self, words: &str) {
            std::fs::write(self.0.join("a/.hikari/dictionary.txt"), words).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn install(folder: &Path, cx: &mut App) {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings
            .update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, true, cx))
            .unwrap();
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace));
        let projects = cx.new(|_| ProjectsEntity::new());
        cx.set_global(ProjectsHandle(projects));
        let first = cx.new(|cx| {
            SpellingServiceEntity::new(
                settings.clone(),
                vec![folder.join("dictionaries")],
                Some(FakeSpelling::loader(None)),
                Arc::new(TaskPool::new(1)),
                cx,
            )
        });
        cx.set_global(SpellingServiceHandle(first.clone()));
        let backend = Arc::new(HarperGrammarBackend::new(PathBuf::new(), folder.into()));
        let grammar =
            cx.new(|cx| GrammarServiceEntity::new(settings, None, folder.into(), backend, cx));
        install_window_spelling(&first, &grammar, cx);
    }

    fn load(cx: &mut TestAppContext) {
        cx.update(|cx| load_dictionaries(|| {}, cx));
        cx.run_until_parked();
    }

    fn set_project(
        window: WindowId,
        root: Option<PathBuf>,
        trusted: bool,
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let project = root.map(|root| OpenProject {
                root,
                name: "p".into(),
                trusted,
            });
            let projects = cx.global::<ProjectsHandle>().0.clone();
            projects.update(cx, |p, cx| p.set_project(window, project, cx));
        });
        cx.run_until_parked();
    }

    fn accepts(window: WindowId, word: &str, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| window_spell_checker(window, cx).check_word(word))
    }

    #[gpui::test]
    fn each_window_checks_with_its_own_project_and_the_shared_user_words(cx: &mut TestAppContext) {
        let folder = Folder::new("spelling");
        folder.write_words("Hikaru\n");
        let (a, b) = (folder.0.join("a"), folder.0.join("b"));
        cx.update(|cx| install(&folder.0, cx));
        assert!(accepts(FIRST_WINDOW, "Hikaru", cx));
        load(cx);
        assert!(!accepts(FIRST_WINDOW, "Hikaru", cx));

        set_project(FIRST_WINDOW, Some(a.clone()), false, cx);
        set_project(SECOND_WINDOW, Some(b), false, cx);
        assert!(accepts(FIRST_WINDOW, "Hikaru", cx));
        assert!(!accepts(SECOND_WINDOW, "Hikaru", cx));

        let changes = Rc::new(Cell::new(0));
        let seen = changes.clone();
        let _marks =
            cx.update(|cx| cx.observe_global::<WindowSpelling>(move |_| seen.set(seen.get() + 1)));
        let add = |window, word: &str, tier| {
            assert!(cx.update(|cx| add_spelling_word(window, word, tier, cx)));
            cx.run_until_parked();
        };
        add(SECOND_WINDOW, "Akira", SpellWordTier::Project);
        add(SECOND_WINDOW, "Mizuki", SpellWordTier::User);
        assert!(changes.get() > 0);
        assert!(accepts(SECOND_WINDOW, "Akira", cx));
        assert!(!accepts(FIRST_WINDOW, "Akira", cx));
        assert!(accepts(FIRST_WINDOW, "Mizuki", cx));

        folder.write_words("Hikaru\nSetsuna\n");
        assert!(!accepts(FIRST_WINDOW, "Setsuna", cx));
        set_project(FIRST_WINDOW, Some(a), true, cx);
        assert!(accepts(FIRST_WINDOW, "Setsuna", cx));

        set_project(FIRST_WINDOW, None, false, cx);
        assert!(!accepts(FIRST_WINDOW, "Hikaru", cx));
        assert!(accepts(FIRST_WINDOW, "Mizuki", cx));
    }

    fn one_line(text: &str) -> DocumentSession {
        let ass = format!(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
        );
        DocumentSession::from_loaded(load_ass(ass.as_bytes()))
    }

    #[gpui::test]
    fn an_ended_check_offers_a_new_one(cx: &mut TestAppContext) {
        let folder = Folder::new("ended-check");
        cx.update(|cx| install(&folder.0, cx));
        load(cx);
        let mut session = one_line("fyne");
        let i18n = I18n::bundled();
        let spelling = cx.update(|cx| window_spelling_service(FIRST_WINDOW, cx));
        spelling.update(cx, |spelling, _| {
            let state = |spelling: &SpellingServiceEntity| {
                spelling.walk_view_state(None, false, false, false, &i18n)
            };
            spelling
                .run_walk_op(1, &mut session, WalkOp::Start)
                .0
                .unwrap();
            assert!(state(spelling).current.is_some());

            spelling.end_walk();
            let idle = state(spelling);
            assert!(idle.current.is_none());
            assert_eq!(idle.empty_action, i18n.get("spelling-check-spelling"));
        });
    }

    #[gpui::test]
    fn a_check_held_back_by_an_invalid_edit_is_not_reported_as_finished(cx: &mut TestAppContext) {
        let folder = Folder::new("held-back-check");
        cx.update(|cx| install(&folder.0, cx));
        load(cx);
        let mut session = one_line("fine\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,fyne");
        let line = session.document().lines().next().unwrap().id;
        let invalid = DraftChange {
            margin_left: Some(-1),
            ..DraftChange::default()
        };
        assert!(session.edit_draft(line, &invalid));
        assert!(session.draft_problem().is_some());
        let i18n = I18n::bundled();
        let spelling = cx.update(|cx| window_spelling_service(FIRST_WINDOW, cx));
        spelling.update(cx, |spelling, _| {
            spelling
                .run_walk_op(1, &mut session, WalkOp::Start)
                .0
                .unwrap();
            let state = spelling.walk_view_state(Some(&session), false, false, false, &i18n);
            assert!(state.current.is_none());
            assert_eq!(
                state.empty_heading,
                i18n.get("documents-the-edited-line-cannot-be")
            );
        });
    }

    #[gpui::test]
    fn a_misspelled_translation_is_shown_in_the_translation(cx: &mut TestAppContext) {
        let folder = Folder::new("translation-context");
        cx.update(|cx| install(&folder.0, cx));
        load(cx);
        let ass = "[Script Info]\nTLMode: Yes\nTLMode Style: O\n\
            [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Bonjour tout le monde\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,fine fyne fine\n";
        let mut session = DocumentSession::from_loaded(load_ass(ass.as_bytes()));
        let i18n = I18n::bundled();
        let spelling = cx.update(|cx| window_spelling_service(FIRST_WINDOW, cx));
        let found = spelling.update(cx, |spelling, _| {
            spelling
                .run_walk_op(1, &mut session, WalkOp::Start)
                .0
                .unwrap();
            spelling
                .walk_view_state(Some(&session), false, false, false, &i18n)
                .current
                .expect("the misspelled translation")
        });
        let (context, mark) = found_in_line(session.document(), &found).unwrap();
        assert_eq!(context, ("fine ".to_owned(), " fine".to_owned()));
        assert_eq!(mark.map(|mark| (mark.start, mark.end)), Some((5, 8)));
    }

    #[gpui::test]
    fn a_check_reads_the_line_still_being_typed(cx: &mut TestAppContext) {
        let folder = Folder::new("typed-line");
        cx.update(|cx| install(&folder.0, cx));
        load(cx);
        assert!(accepts(FIRST_WINDOW, "fine", cx));
        let mut session = one_line("fine");
        let line = session.document().lines().next().unwrap().id;
        let i18n = I18n::bundled();
        let mut typed_then = |text: &str, op, cx: &mut TestAppContext| {
            assert!(session.edit_draft_text(line, text.into()));
            let spelling = cx.update(|cx| window_spelling_service(FIRST_WINDOW, cx));
            spelling.update(cx, |spelling, _| {
                let step = spelling.run_walk_op(1, &mut session, op).0.unwrap();
                let state = spelling.walk_view_state(Some(&session), false, false, false, &i18n);
                (step.restarted, state.current.map(|found| found.word))
            })
        };
        let misspelled = Some("fyne".to_owned());
        assert_eq!(typed_then("fyne", WalkOp::Start, cx), (false, misspelled));
        assert_eq!(typed_then("fine", WalkOp::Activated, cx), (true, None));
    }
}
