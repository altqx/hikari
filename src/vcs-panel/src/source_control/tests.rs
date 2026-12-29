use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use std::{env, fs, process};

use futures::channel::mpsc;
use futures::{FutureExt as _, StreamExt as _, select_biased};
use gpui::{App, AppContext as _, Entity, Task, Window};
use hikari_document::{BackgroundLoadOptions, DocumentId, LineId};
use hikari_seams::NoopCredentialStore;
use hikari_settings::WindowId;
use hikari_shell::{DialogHost, I18nEntity, install_shell_globals};
use hikari_test_support::{HeadlessSession, run_headless_no_gpu, viewport};
use hikari_vcs::hosts::accounts::TokenGrant;
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::hosts::sign_in::{HostSignIn, HostSignIns, Keep};
use hikari_vcs::hosts::{HttpRequest, HttpResponse, HttpTransport, SignInMethod};
use hikari_vcs::{AskedGit, FileStatusKind, GitEngine, GitWork, TrustMode, VcsFailure, VcsProblem};
use serde_json::json;

use super::actions::Actions;
use super::committer::COMMITTER_DIALOG;
use super::questions::{CANCEL, GO};
use super::{
    AiQuestion, FolderChosen, KeptFromAi, Repository, SourceControl, SourceControlApp,
    SourceControlHandle, SourceControlPanelView, Tab, Trash, do_thread_work,
};

pub(super) const SHELL: WindowId = WindowId(0);
const LONGEST_WAIT: Duration = Duration::from_secs(120);

pub(super) struct TestApp;

impl SourceControlApp for TestApp {
    fn is_trusted(&self, _: &Path, _: &App) -> bool {
        true
    }
    fn ask_to_trust(&self, _: &Path, _: &mut App) {}
    fn trust_folder(&self, _: &Path, _: &mut App) {}
    fn is_unsaved(&self, _: DocumentId, _: &App) -> bool {
        false
    }
    fn finish_edits(&self, _: &mut App) {}
    fn note_removed(&self, _: Vec<DocumentId>, _: &mut App) {}
    fn reload_changed(&self, _: Vec<DocumentId>, _: &mut App) {}
    fn save_document(&self, _: DocumentId, _: &mut App) -> Task<bool> {
        Task::ready(false)
    }
    fn trash(&self) -> Trash {
        Arc::new(|_| Err(io::ErrorKind::Unsupported.into()))
    }
    fn shown_lines(&self, _: &App) -> Option<HashSet<LineId>> {
        None
    }
    fn load_options(&self) -> BackgroundLoadOptions {
        BackgroundLoadOptions::default()
    }
    fn open_file(&self, _: &Path, _: &mut Window, _: &mut App) {}
    fn open_at_line(&self, _: &Path, _: usize, _: &mut Window, _: &mut App) {}
    fn show_in_folder(&self, _: &Path, _: &mut App) {}
    fn show_in_explorer(&self, _: &Path, _: &mut Window, _: &mut App) {}
    fn open_folder(&self, _: &mut Window, _: &mut App) {}
    fn open_project(&self, _: &Path, _: &mut Window, _: &mut App) {}
    fn projects_folder(&self, _: &App) -> PathBuf {
        PathBuf::new()
    }
    fn choose_folder(&self, _: FolderChosen, _: &mut App) {}
    fn can_ask_ai(&self, _: &App) -> bool {
        false
    }
    fn kept_from_ai(&self, _: &Path, _: Option<&Path>, _: &App) -> KeptFromAi {
        KeptFromAi::new(|_| Ok(true))
    }
    fn ask_ai(&self, _: AiQuestion, _: &mut App) -> Task<Result<String, String>> {
        Task::ready(Err(String::new()))
    }
    fn askpass_helper(&self) -> Option<PathBuf> {
        None
    }
    fn driver_program(&self) -> Option<PathBuf> {
        None
    }
    fn choose_git(&self, _: &mut Window, _: &mut App) {}
}

pub(super) struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("hikari-source-control-{}-{id}", process::id());
        let root = env::temp_dir().join(name);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn wait_until<T: 'static>(
    session: &HeadlessSession,
    watched: &Entity<T>,
    is_there: impl Fn(&T) -> bool,
) {
    let (changed, mut changes) = mpsc::unbounded();
    let _watch = session.update(|cx| {
        cx.observe(watched, move |_, _| {
            let _ = changed.unbounded_send(());
        })
    });
    let now = || session.update(|cx| is_there(watched.read(cx)));
    let mut too_long = session
        .update(|cx| cx.background_executor().timer(LONGEST_WAIT))
        .fuse();
    while !now() {
        select_biased! {
            _ = changes.next() => {}
            () = too_long => panic!("it never got there"),
        }
    }
}

async fn wait_for(
    session: &HeadlessSession,
    source_control: &Entity<SourceControl>,
    is_there: impl Fn(&Repository) -> bool,
) {
    wait_until(session, source_control, |it| {
        it.current(SHELL).is_some_and(&is_there)
    })
    .await;
}

pub(super) fn new_repository(root: &Path) -> GitEngine {
    let mut git = GitEngine::new();
    git.set_trust(TrustMode::Trusted);
    git.init(root, "main").unwrap();
    for (key, value) in [
        ("user.name", "Ana"),
        ("user.email", "ana@example.com"),
        ("commit.gpgSign", "false"),
    ] {
        git.config_set_local(root, key, value).unwrap();
    }
    git
}

#[test]
fn a_plugin_finds_the_repository_of_an_open_file_before_the_panel_was_shown() {
    let folder = Folder::new();
    new_repository(&folder.0);
    let file = folder.0.join("ep01.ass");
    fs::write(&file, "signs").unwrap();
    run_headless_no_gpu(move |session| async move {
        let source_control = session.update(|cx| {
            install_shell_globals(cx);
            let made = cx.new(|cx| SourceControl::new(Rc::new(TestApp), GitEngine::new(), cx));
            cx.set_global(SourceControlHandle(made.clone()));
            made
        });
        let status = |file: Option<PathBuf>| {
            let asked = AskedGit {
                work: GitWork::Status {},
                repository: None,
                project: None,
                file,
                line: None,
                by_plugin: true,
            };
            session.update(|cx| {
                cx.spawn(async move |cx| do_thread_work(asked, Arc::new(|| true), cx).await)
            })
        };
        let nothing_open = status(Some(file.clone()))
            .await
            .map_err(|failure| failure.problem);
        assert_eq!(nothing_open, Err(VcsProblem::NoRepository));
        session.update(|cx| {
            let tab = Tab {
                document: DocumentId(1),
                path: file.clone(),
            };
            source_control.update(cx, |it, cx| it.set_tabs(SHELL, vec![tab], None, cx));
        });
        for current in [Some(file.clone()), None] {
            let told = status(current).await.unwrap();
            assert_eq!(
                (&told["branch"], &told["leftOut"]),
                (&json!("main"), &json!(1))
            );
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_thread_or_plugin_changes_nothing_during_the_users_own_change_or_after_it_stopped() {
    let folder = Folder::new();
    let git = new_repository(&folder.0);
    fs::write(folder.0.join("ep01.ass"), "signs").unwrap();
    let opened = folder.0.clone();
    run_headless_no_gpu(move |session| async move {
        let source_control = session.update(|cx| {
            install_shell_globals(cx);
            let made = cx.new(|cx| SourceControl::new(Rc::new(TestApp), GitEngine::new(), cx));
            cx.set_global(SourceControlHandle(made.clone()));
            made.update(cx, |it, cx| it.set_project(SHELL, Some(opened), cx));
            made
        });
        let is_read = |repo: &Repository| repo.groups.changes.len() == 1;
        wait_for(&session, &source_control, is_read).await;
        let root = session.update(|cx| {
            let repo = source_control.read(cx).current(SHELL).unwrap();
            repo.root.clone()
        });
        let work = |work: GitWork, is_busy: bool, is_wanted: bool| {
            let asked = AskedGit {
                work,
                repository: Some(root.clone()),
                project: None,
                file: None,
                line: None,
                by_plugin: true,
            };
            session.update(|cx| {
                source_control.update(cx, |it, cx| it.set_busy(&root, is_busy, cx));
                cx.spawn(async move |cx| {
                    let done = do_thread_work(asked, Arc::new(move || is_wanted), cx).await;
                    done.map_err(|failure| failure.problem)
                })
            })
        };
        let stage = |is_busy, is_wanted| {
            let paths = json!({ "paths": ["ep01.ass"] });
            work(
                GitWork::read("vcs.stage", &paths).unwrap(),
                is_busy,
                is_wanted,
            )
        };
        let (release, held) = std::sync::mpsc::channel::<()>();
        let first = session.update(|cx| {
            let (nobody, _) = mpsc::unbounded();
            let hold = move |_: &GitEngine, _: &Path| Ok(held.recv().is_ok());
            source_control.update(cx, |it, cx| {
                it.run(
                    &root,
                    "source-control-thread-changes",
                    false,
                    nobody,
                    hold,
                    cx,
                )
            })
        });
        let queued = work(GitWork::Fetch {}, false, true);
        wait_for(&session, &source_control, Repository::is_syncing).await;
        session.update(|cx| source_control.update(cx, |it, cx| it.set_busy(&root, true, cx)));
        release.send(()).unwrap();
        assert_eq!(first.await, Ok(true));
        assert_eq!(queued.await, Err(VcsProblem::Locked));

        assert_eq!(stage(true, true).await, Err(VcsProblem::Locked));
        assert_eq!(stage(false, false).await, Err(VcsProblem::Cancelled));
        let staged = || git.status(&root).unwrap().entries[0].kind != FileStatusKind::Untracked;
        assert!(!staged());
        assert_eq!(stage(false, true).await, Ok(json!({})));
        assert!(staged());
        Ok(())
    })
    .unwrap();
}

#[test]
fn commit_all_commits_new_subtitles_and_leaves_video_out() {
    let folder = Folder::new();
    let root = folder.0.clone();
    let git = new_repository(&root);
    fs::write(root.join("ep01.ass"), "signs").unwrap();
    fs::write(root.join("ep01.mkv"), "video").unwrap();

    let opened = root.clone();
    run_headless_no_gpu(move |session| async move {
        let source_control = session.update(|cx| {
            install_shell_globals(cx);
            cx.new(|cx| SourceControl::new(Rc::new(TestApp), GitEngine::new(), cx))
        });
        let shown = source_control.clone();
        let window = session
            .open_window(viewport(320, 640), move |window, cx| {
                cx.new(|cx| SourceControlPanelView::new(shown, window, cx))
            })
            .await?;
        session.update(|cx| {
            source_control.update(cx, |it, cx| it.set_project(SHELL, Some(opened), cx));
        });
        wait_for(&session, &source_control, |repo| {
            repo.groups.changes.len() == 2
        })
        .await;

        session.update_window(window, |_, window, cx| {
            source_control.update(cx, |it, cx| {
                let root = it.current(SHELL).unwrap().root.clone();
                it.set_message(&root, "Episode 1".to_owned(), cx);
            });
            Actions::new(&source_control, SHELL).commit(window, cx);
        })?;
        wait_for(&session, &source_control, |repo| {
            !repo.is_busy() && repo.groups.changes.len() == 1
        })
        .await;
        session.update(|cx| {
            let repo = source_control.read(cx).current(SHELL).unwrap();
            assert_eq!(repo.groups.changes[0].path, "ep01.mkv");
            assert_eq!(repo.message, "");
        });
        Ok(())
    })
    .unwrap();
    assert_eq!(git.log(&root, None, 5).unwrap()[0].summary, "Episode 1");
}

struct SiteOfAna;

impl HttpTransport for SiteOfAna {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
        assert_eq!(request.url, "https://api.github.com/user");
        let user = json!({ "id": 17, "login": "ana", "name": "Ana B", "email": null });
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: user.to_string().into_bytes(),
        })
    }
}

#[test]
fn a_first_commit_asks_who_commits_and_goes_on_with_the_answer() {
    let (folder, home) = (Folder::new(), Folder::new());
    let root = folder.0.clone();
    let mut git = GitEngine::new();
    git.set_trust(TrustMode::Trusted);
    git.set_home_override(Some(home.0.clone()));
    git.init(&root, "main").unwrap();
    git.config_set_local(&root, "user.useConfigOnly", "true")
        .unwrap();
    fs::write(root.join("ep01.ass"), "signs").unwrap();
    let refused = git.commit(&root, "Episode 1", false).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::NoCommitter);

    let sign_ins = HostSignIns::new(Arc::new(NoopCredentialStore), home.0.join("locks"));
    let grant = TokenGrant::pasted("token");
    let ana = HostSignIn::new("ana".to_owned(), SignInMethod::Token, grant);
    sign_ins
        .save("github.com", &ana, Keep::UntilClosed)
        .unwrap();
    let hosts = Hosts::new(Arc::new(SiteOfAna), Arc::new(sign_ins));

    let (opened, engine) = (root.clone(), git.clone());
    run_headless_no_gpu(move |session| async move {
        let source_control = session.update(|cx| {
            install_shell_globals(cx);
            cx.new(|cx| {
                let mut it = SourceControl::new(Rc::new(TestApp), engine.clone(), cx);
                it.set_hosts(hosts);
                it.set_project(SHELL, Some(opened), cx);
                it
            })
        });
        let dialogs = session.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.new(|_| DialogHost::new(i18n))
        });
        let shown = dialogs.clone();
        let window = session
            .open_window(viewport(640, 480), move |_, _| shown)
            .await?;
        wait_for(&session, &source_control, |repo| {
            repo.groups.changes.len() == 1
        })
        .await;
        let root = session.update(|cx| {
            source_control.update(cx, |it, cx| {
                let root = it.current(SHELL).unwrap().root.clone();
                it.set_message(&root, "Episode 1".to_owned(), cx);
                root
            })
        });

        for answer in [CANCEL, GO] {
            session.update_window(window, |_, window, cx| {
                Actions::new(&source_control, SHELL).commit(window, cx);
            })?;
            wait_until(&session, &dialogs, |it| {
                it.top_id() == Some(COMMITTER_DIALOG)
            })
            .await;
            session.update(|cx| dialogs.update(cx, |it, cx| it.choose(Some(answer), cx)));
            wait_for(&session, &source_control, |repo| !repo.is_busy()).await;
            if answer == CANCEL {
                let entries = engine.status(&root).unwrap().entries;
                assert_eq!(entries[0].kind, FileStatusKind::Untracked);
            }
        }
        Ok(())
    })
    .unwrap();
    let commit = &git.log(&root, None, 5).unwrap()[0];
    assert_eq!((&*commit.summary, &*commit.author), ("Episode 1", "Ana B"));
    let settings = fs::read_to_string(home.0.join(".gitconfig")).unwrap();
    assert!(settings.contains("email = 17+ana@users.noreply.github.com"));
}
