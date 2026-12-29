use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, Subscription, Task,
    Window,
};
use hikari_document::{DocumentId, LineId};
use hikari_seams::{RowMark, RowMarkKind};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, HotkeyWindow, ProblemsHandle, WorkspaceHandle,
};
use hikari_vcs::VcsProblem;
use hikari_vcs::hosts::GitHostClient as _;
use hikari_vcs::hosts::discussion::{Discussion, Thread};
use hikari_vcs::hosts::overview::PullRequestRow;
use serde_json::Value;

use super::service::{PAUSE, PullRequests};
use super::tab::open_pull_request;
use crate::accounts::accounts;
use crate::source_control::{SourceControl, in_window};

/// The source of these marks among all marks of the Grid.
const THREAD_MARKS_SOURCE: &str = "vcs.review";
const OPEN_THREAD: &str = "source_control.open_review_thread";
const AFTER_AN_EDIT: Duration = Duration::from_millis(300);
const AFTER_A_FAILURE: Duration = Duration::from_secs(60);
const MOST_WORDS: usize = 80;

#[derive(Clone)]
struct ThreadMarksHandle(Entity<ThreadMarks>);

impl Global for ThreadMarksHandle {}

/// The current branch's pull request, as it was read for `row`.
struct Reviewed {
    root: PathBuf,
    row: PullRequestRow,
    about: Option<Rc<Discussion>>,
    retry_at: Option<Instant>,
}

impl Reviewed {
    fn may_read_again(&self) -> bool {
        self.retry_at.is_some_and(|at| at <= Instant::now())
    }
}

/// Marks the Lines of the active document that open review threads are about, while the pull
/// request's branch is checked out.
struct ThreadMarks {
    pull_requests: Entity<PullRequests>,
    source_control: Entity<SourceControl>,
    reviewed: Option<Reviewed>,
    reading: Task<()>,
    document: Option<DocumentId>,
    session: Option<Subscription>,
    found: Vec<(LineId, Thread)>,
    work: Task<()>,
    _watches: Vec<Subscription>,
}

fn active_session(cx: &App) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let document = workspace.active_document()?;
    Some((document, workspace.session_entity(document)?))
}

impl ThreadMarks {
    fn new(pull_requests: Entity<PullRequests>, cx: &mut Context<Self>) -> Self {
        let source_control = pull_requests.read(cx).source_control().clone();
        let mut watches = vec![
            cx.observe(&pull_requests, |this, _, cx| this.follow(cx)),
            cx.observe(&source_control, |this, _, cx| this.follow(cx)),
        ];
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) {
            watches.push(cx.observe(&workspace, |this, _, cx| this.follow(cx)));
        }
        Self {
            pull_requests,
            source_control,
            reviewed: None,
            reading: Task::ready(()),
            document: None,
            session: None,
            found: Vec::new(),
            work: Task::ready(()),
            _watches: watches,
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let active = active_session(cx);
        let document = active.as_ref().map(|(document, _)| *document);
        let is_other = document != self.document;
        if is_other {
            self.document = document;
            self.show(Vec::new(), cx);
            self.session = active.map(|(_, session)| {
                cx.subscribe(&session, |this, _, event: &DocumentSessionChanged, cx| {
                    if event.diff.document {
                        this.look(AFTER_AN_EDIT, cx);
                    }
                })
            });
        }
        let current = document.and_then(|document| {
            let (repo, _) = self.source_control.read(cx).file_of(document)?;
            let lists = self.pull_requests.read(cx).lists(&repo.root)?;
            let row = lists.of_branch().filter(|row| row.is_open())?;
            Some((repo.root.clone(), row.clone()))
        });
        let known = self.reviewed.as_ref();
        let is_known = match (&current, known) {
            (Some((root, row)), Some(known)) => {
                *root == known.root && *row == known.row && !known.may_read_again()
            }
            (None, None) => true,
            _ => false,
        };
        if !is_known {
            self.read(current, cx);
        }
        let reviewed = self.reviewed.as_ref();
        let has_threads = reviewed.is_some_and(|it| it.about.is_some());
        if is_other || !has_threads {
            self.look(Duration::ZERO, cx);
        }
    }

    fn read(&mut self, current: Option<(PathBuf, PullRequestRow)>, cx: &mut Context<Self>) {
        let Some((root, row)) = current else {
            self.reviewed = None;
            self.reading = Task::ready(());
            return;
        };
        let number = row.number;
        let before = self.reviewed.take();
        let same = before.filter(|it| it.root == root && it.row.number == number);
        let lists = self.pull_requests.read(cx).lists(&root);
        let hosts = accounts(cx).map(|it| it.read(cx).hosts().clone());
        if let (Some(at), Some(hosts)) = (lists.map(|lists| lists.at.clone()), hosts) {
            let asked = cx.background_spawn(async move {
                let client = hosts.client(at.instance);
                client.discussion(&at.repo, number)
            });
            self.reading = cx.spawn(async move |this, cx| {
                let about = asked.await;
                let _ = this.update(cx, |this, cx| match (&mut this.reviewed, about) {
                    (Some(reviewed), Ok(about)) => {
                        reviewed.about = Some(Rc::new(about));
                        this.look(Duration::ZERO, cx);
                    }
                    (Some(reviewed), Err(failure)) => {
                        let wait = match failure.problem {
                            VcsProblem::TooManyRequests => PAUSE,
                            _ => AFTER_A_FAILURE,
                        };
                        reviewed.retry_at = Some(Instant::now() + wait);
                    }
                    _ => {}
                });
            });
        }
        self.reviewed = Some(Reviewed {
            root,
            row,
            about: same.and_then(|it| it.about),
            retry_at: None,
        });
    }

    fn look(&mut self, wait: Duration, cx: &mut Context<Self>) {
        let threads = self.threads_here(cx);
        let session = active_session(cx).map(|(_, session)| session);
        let (Some((path, threads)), Some(session), Some(reviewed)) =
            (threads, session, &self.reviewed)
        else {
            self.work = Task::ready(());
            self.show(Vec::new(), cx);
            return;
        };
        let head = reviewed.row.head_commit.clone();
        let root = reviewed.root.clone();
        let git = self.source_control.read(cx).engine_for(&root, cx);
        self.work = cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let now = session.read_with(cx, |session, _| session.document().clone());
            let found = cx.background_spawn(async move {
                let asked = threads.iter().map(|thread| {
                    let commit = thread.commit.as_ref().unwrap_or(&head);
                    let line = thread.line.and_then(|line| line.new).unwrap_or(1);
                    (commit.clone(), line as usize - 1)
                });
                let asked: Vec<_> = asked.collect();
                let lines = git.lines_now(&root, &path, &now, &asked);
                let found = lines.into_iter().zip(threads);
                found
                    .filter_map(|(line, thread)| Some((line?, thread)))
                    .collect()
            });
            let found = found.await;
            let _ = this.update(cx, |this, cx| this.show(found, cx));
        });
    }

    fn threads_here(&self, cx: &App) -> Option<(String, Vec<Thread>)> {
        let about = self.reviewed.as_ref()?.about.as_ref()?;
        let (_, path) = self.source_control.read(cx).file_of(self.document?)?;
        let is_here = |thread: &&Thread| {
            let is_on_new = thread.line.is_some_and(|line| line.new.is_some());
            let is_lost = thread.is_outdated && thread.commit.is_none();
            thread.path == path && !thread.is_resolved && is_on_new && !is_lost
        };
        let threads: Vec<Thread> = about.threads.iter().filter(is_here).cloned().collect();
        (!threads.is_empty()).then_some((path, threads))
    }

    fn show(&mut self, found: Vec<(LineId, Thread)>, cx: &mut Context<Self>) {
        if self.found == found {
            return;
        }
        self.found = found;
        let marks = self.found.iter().map(|(line, thread)| RowMark {
            line: *line,
            kind: RowMarkKind::ReviewThread {
                thread_id: thread.id.clone(),
            },
            note: note(thread),
            command_id: Some(OPEN_THREAD.into()),
        });
        let marks = marks.collect();
        if let Some(problems) = cx.try_global::<ProblemsHandle>().map(|it| it.0.clone()) {
            problems.update(cx, |problems, cx| {
                problems.replace_row_marks(THREAD_MARKS_SOURCE, marks, cx);
            });
        }
        cx.notify();
    }

    fn thread_on_active_line(&self, cx: &App) -> Option<(PathBuf, u64, String)> {
        let (_, session) = active_session(cx)?;
        let active = session.read(cx).selection().active?;
        let (_, thread) = self.found.iter().find(|(line, _)| *line == active)?;
        self.on_pull_request(thread.id.clone())
    }

    fn on_pull_request(&self, thread: String) -> Option<(PathBuf, u64, String)> {
        let reviewed = self.reviewed.as_ref()?;
        Some((reviewed.root.clone(), reviewed.row.number, thread))
    }
}

fn note(thread: &Thread) -> String {
    let Some(first) = thread.comments.first() else {
        return String::new();
    };
    let words = first.body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = words.chars().take(MOST_WORDS).collect();
    if short.len() < words.len() {
        short.push('…');
    }
    match thread.comments.len() {
        1 => format!("{}: {short}", first.author),
        count => format!("{}: {short} (+{})", first.author, count - 1),
    }
}

fn open_thread(thread: Option<String>, shell: WindowId, window: &mut Window, cx: &mut App) {
    let Some(marks) = cx.try_global::<ThreadMarksHandle>().map(|it| it.0.clone()) else {
        return;
    };
    let marks = marks.read(cx);
    let found = match thread {
        Some(thread) => marks.on_pull_request(thread),
        None => marks.thread_on_active_line(cx),
    };
    let Some((root, number, thread)) = found else {
        return;
    };
    let pull_requests = marks.pull_requests.clone();
    open_pull_request(&root, number, shell, window, cx);
    pull_requests.update(cx, |it, cx| it.want_thread(root, number, thread, cx));
}

/// Marks Lines with review threads from now on, and registers the command that opens one.
pub fn install_thread_marks(pull_requests: &Entity<PullRequests>, cx: &mut App) {
    let marks = cx.new(|cx| ThreadMarks::new(pull_requests.clone(), cx));
    cx.set_global(ThreadMarksHandle(marks));
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        if registry.descriptor(OPEN_THREAD).is_none() {
            registry.register(CommandDescriptor::custom(OPEN_THREAD, HotkeyWindow::Grid));
        }
        registry.register_handler(OPEN_THREAD, |args, window, cx| {
            let thread = args.get("thread").and_then(Value::as_str);
            let thread = thread.map(str::to_owned);
            in_window(window, cx, move |shell, window, cx| {
                open_thread(thread, shell, window, cx);
            });
            Ok(Value::Null)
        });
        registry.set_availability(OPEN_THREAD, |cx| {
            let marks = cx.try_global::<ThreadMarksHandle>();
            match marks.is_some_and(|marks| !marks.0.read(cx).found.is_empty()) {
                true => CommandAvailability::Enabled,
                false => CommandAvailability::Disabled(None),
            }
        });
    });
}
