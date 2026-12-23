//! Writes saves off the window's thread, and what has to wait until they are over.

use std::collections::HashMap;
use std::fs;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, Global, Task};
use hikari_ass::{encode_subtitle, with_generator_comment};
use hikari_document::document_files::edited_keys;
use hikari_document::{
    DocumentId, EndedSave, PermitId, SaveCompletion, SaveJob, SavePlan, SaveQueue, SaveTarget,
    SaveTicket, SubtitleDocument, SubtitleFormat, WakeFn, WriteOutcome, atomic_write,
    document_with_save_extras,
};
use hikari_hss_session::{LocalPath, MovedPaths};
use hikari_shell::{CommandError, TaskPoolGlobal, WorkspaceHandle};
use hikari_subtitle::SavePlace;
use hikari_task_pool::TaskPool;
use hikari_text_encoding::is_wide_text;
use serde_json::{Value, json};

use crate::automation_plugins::formats::set_file_format;
use crate::document_commands::{
    SAVE_FAILED, SaveFailure, Saved, destination_of, save_target_of, tell_encoding_not_chosen,
    tell_not_written, would_mix_encodings,
};
use crate::lifecycle::hss::{
    NotSaved, encode_for_save, tell_local_paths, tell_not_saved, tell_unreachable,
};
use crate::lifecycle::hss_saved::{AssCopy, NoAss, after_save};

const GENERATOR_URL: &[u8] = b"https://github.com/altqx/hikari";
static NEXT_SAVE_PERMIT: AtomicU64 = AtomicU64::new(1);

type Then = Box<dyn FnOnce(&mut App)>;

/// The saves a step waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Awaited {
    All,
    Of(Vec<DocumentId>),
}

struct Asked {
    ticket: SaveTicket,
    document: DocumentId,
    target: SaveTarget,
    number: u64,
}

struct Saves {
    queue: SaveQueue<Finished, Saved>,
    asked: Vec<Asked>,
    waiting: Vec<(Awaited, Then)>,
    /// Without the app's pool every save is over when it returns.
    in_background: bool,
    _wake: Task<()>,
}

impl Global for Saves {}

impl Saves {
    fn is_over(&self, awaited: &Awaited) -> bool {
        match awaited {
            Awaited::All => self.queue.is_idle(),
            Awaited::Of(documents) => !documents.iter().any(|&id| self.queue.is_saving(id)),
        }
    }
}

/// The newest save of each document that was written, for each file it went to.
#[derive(Default)]
struct SavesWritten(HashMap<DocumentId, HashMap<SaveTarget, u64>>);

impl Global for SavesWritten {}

pub(crate) struct StartedSave {
    pub(crate) number: u64,
    pub(crate) plan: SavePlan,
    /// The file the tab had when the save started.
    pub(crate) tab_file: Option<PathBuf>,
}

impl StartedSave {
    /// Whether a save the user asked for later has written this one's file, or is about to.
    pub(crate) fn later_one_has_its_file(&self, cx: &App) -> bool {
        let target = SaveTarget::of(&self.plan.destination);
        let is_later = |asked: &Asked| {
            asked.document == self.plan.document
                && asked.target == target
                && asked.number > self.number
        };
        self.later_saves(cx).any(|file| *file == target)
            || cx
                .try_global::<Saves>()
                .is_some_and(|saves| saves.asked.iter().any(is_later))
    }

    fn later_one_was_written(&self, cx: &App) -> bool {
        self.later_saves(cx).next().is_some()
    }

    fn later_saves<'a>(&self, cx: &'a App) -> impl Iterator<Item = &'a SaveTarget> + use<'a> {
        let number = self.number;
        cx.try_global::<SavesWritten>()
            .and_then(|written| written.0.get(&self.plan.document))
            .into_iter()
            .flatten()
            .filter(move |(_, newest)| **newest > number)
            .map(|(file, _)| file)
    }

    /// Whether the tab got another file meanwhile, so that this save only leaves a copy.
    fn only_leaves_a_copy(&self, cx: &App) -> bool {
        let now = destination_of(self.plan.document, None, cx);
        now != self.tab_file
            && now.as_ref() != Some(&self.plan.destination)
            && (!self.plan.save_as || self.later_one_was_written(cx))
    }

    pub(crate) fn record_failure(self, cx: &mut App) {
        if self.only_leaves_a_copy(cx) || self.later_one_was_written(cx) {
            return;
        }
        apply(completion_of(self.plan, WriteOutcome::Failed, None), cx);
    }
}

pub(crate) enum Content {
    Own,
    Plugin { format: String, bytes: Vec<u8> },
}

/// Everything a save needs off the window's thread.
struct SaveWork {
    save: StartedSave,
    content: Content,
    known_bytes: Option<Vec<u8>>,
    keeps_earlier: bool,
    ass: Option<AssCopy>,
}

struct Finished {
    save: StartedSave,
    format: Option<String>,
    result: Result<Written, NotWritten>,
}

struct Written {
    outcome: WriteOutcome,
    bytes: Vec<u8>,
    earlier: Option<Vec<u8>>,
    hss: Option<HssWritten>,
}

struct HssWritten {
    local_paths: Vec<LocalPath>,
    moved: Option<MovedPaths>,
    ass: Option<Result<(), NoAss>>,
}

enum NotWritten {
    Hss(NotSaved, Box<SubtitleDocument>),
    EncodingNotChosen,
    File(String),
}

impl SaveWork {
    fn run(mut self) -> Finished {
        let result = catch_unwind(AssertUnwindSafe(|| self.write()))
            .unwrap_or_else(|_| Err(NotWritten::File("the save panicked".into())));
        let format = match self.content {
            Content::Own => None,
            Content::Plugin { format, .. } => Some(format),
        };
        Finished {
            save: self.save,
            format,
            result,
        }
    }

    fn write(&mut self) -> Result<Written, NotWritten> {
        let plan = &self.save.plan;
        let target = save_target_of(&plan.destination)
            .map_err(|error| NotWritten::File(error.to_string()))?;
        if let Content::Plugin { bytes, .. } = &mut self.content {
            return write_file(&target, mem::take(bytes), self.keeps_earlier);
        }
        let document = document_with_save_extras(plan)
            .unwrap_or_else(|| SubtitleDocument::new(plan.snapshot.parts.clone()));
        let placed_media = edited_keys(&plan.project_garbage);
        let place = SavePlace {
            file: &plan.destination,
            placed_media: &placed_media,
        };
        match encode_for_save(&document, place) {
            Some(Err(why)) => Err(NotWritten::Hss(why, Box::new(document))),
            Some(Ok(save)) => {
                let mut written = write_file(&target, save.bytes, self.keeps_earlier)?;
                written.hss = Some(HssWritten {
                    local_paths: save.local_paths,
                    moved: save.moved,
                    ass: self.ass.as_ref().map(|ass| ass.write(&document)),
                });
                Ok(written)
            }
            None => {
                let bytes = encode_text(plan, &document);
                let source = &plan.snapshot.parts.source;
                if would_mix_encodings(source, &bytes, self.known_bytes.as_deref()) {
                    return Err(NotWritten::EncodingNotChosen);
                }
                write_file(&target, bytes, self.keeps_earlier)
            }
        }
    }
}

fn write_file(target: &Path, bytes: Vec<u8>, keeps_earlier: bool) -> Result<Written, NotWritten> {
    let earlier = keeps_earlier.then(|| fs::read(target).ok()).flatten();
    match atomic_write(target, &bytes, None) {
        Ok(outcome) if outcome.published() => Ok(Written {
            outcome,
            bytes,
            earlier,
            hss: None,
        }),
        Ok(outcome) => Err(NotWritten::File(format!("{outcome:?}"))),
        Err(error) => Err(NotWritten::File(format!("{error:?}"))),
    }
}

fn encode_text(plan: &SavePlan, document: &SubtitleDocument) -> Vec<u8> {
    let bytes = encode_subtitle(document.parts(), plan.options);
    match plan.generator_version.as_deref() {
        Some(version)
            if plan.snapshot.parts.format == SubtitleFormat::Ass && !version.is_empty() =>
        {
            let generator = [b"Script generated by HikariSub v", version].concat();
            with_generator_comment(bytes, &generator, GENERATOR_URL)
        }
        _ => bytes,
    }
}

fn completion_of(
    plan: SavePlan,
    outcome: WriteOutcome,
    written_bytes: Option<Vec<u8>>,
) -> SaveCompletion {
    SaveCompletion {
        permit: PermitId(NEXT_SAVE_PERMIT.fetch_add(1, Ordering::Relaxed)),
        document: plan.document,
        generation: plan.generation,
        content: plan.snapshot.content,
        destination: plan.destination,
        save_as: plan.save_as,
        outcome,
        written_bytes,
        previous_bytes: None,
        active_line: plan.active_line,
        layout: plan.layout,
        error: None,
    }
}

/// Whether the document took it: one that was closed or read again meanwhile doesn't.
fn apply(completion: SaveCompletion, cx: &mut App) -> bool {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.clone()) else {
        return false;
    };
    workspace.update(cx, |ws, cx| ws.apply_save_completion(completion, cx))
}

fn install(cx: &mut App) {
    if cx.has_global::<Saves>() {
        return;
    }
    let (tx, mut rx) = mpsc::unbounded();
    let wake = cx.spawn(async move |cx| {
        while rx.next().await.is_some() {
            cx.update(finish_ended);
        }
    });
    let app_pool = cx.try_global::<TaskPoolGlobal>();
    let app_pool = app_pool.map(|pool| Arc::clone(&pool.0));
    let in_background = app_pool.is_some();
    let on_ended: WakeFn = Arc::new(move || {
        let _ = tx.unbounded_send(());
    });
    // MUST KILL: gpui's test scheduler refuses a wake from another thread, so tests call `drain`.
    let on_ended = (!cfg!(test)).then_some(on_ended);
    cx.set_global(Saves {
        queue: SaveQueue::new(
            app_pool.unwrap_or_else(|| Arc::new(TaskPool::new(1))),
            on_ended,
        ),
        asked: Vec::new(),
        waiting: Vec::new(),
        in_background,
        _wake: wake,
    });
    cx.on_app_quit(|cx| {
        drain(cx);
        async {}
    })
    .detach();
}

/// Writes `save` in the background; `done` runs once it is written or has failed.
pub(crate) fn write_in_background(save: StartedSave, content: Content, done: Saved, cx: &mut App) {
    install(cx);
    let plan = &save.plan;
    let (document, destination, save_as) = (plan.document, plan.destination.clone(), plan.save_as);
    let known_bytes = is_wide_text(&plan.snapshot.parts.source)
        .then(|| cx.try_global::<WorkspaceHandle>())
        .flatten()
        .and_then(|ws| ws.0.read(cx).known_bytes(document).map(<[u8]>::to_vec));
    let number = save.number;
    let work = SaveWork {
        ass: AssCopy::wanted(document, &destination, cx),
        keeps_earlier: crate::lifecycle::keeps_earlier_saves(cx),
        known_bytes,
        content,
        save,
    };
    let target = SaveTarget::of(&destination);
    let saves = cx.global_mut::<Saves>();
    let in_background = saves.in_background;
    let ticket = saves.queue.ask(SaveJob {
        document,
        destination,
        save_as,
        work: Box::new(move || work.run()),
        waiter: done,
    });
    saves.asked.push(Asked {
        ticket,
        document,
        target,
        number,
    });
    if in_background {
        finish_ended(cx);
    } else {
        drain(cx);
    }
}

fn finish_ended(cx: &mut App) {
    loop {
        let ended = cx.global_mut::<Saves>().queue.poll();
        if ended.is_empty() {
            return;
        }
        for save in ended {
            finish(save, cx);
        }
    }
}

/// Waits for every save, for an exit that can't be put off. Gives the documents that weren't saved.
pub(crate) fn drain(cx: &mut App) -> Vec<DocumentId> {
    let mut failed = Vec::new();
    while cx.has_global::<Saves>() {
        let Some(ended) = cx.global_mut::<Saves>().queue.wait_for_next() else {
            break;
        };
        let document = ended.document;
        failed.retain(|&id| id != document);
        if !finish(ended, cx) {
            failed.push(document);
        }
    }
    failed
}

fn finish(ended: EndedSave<Finished>, cx: &mut App) -> bool {
    let EndedSave {
        ticket,
        document,
        destination,
        result,
        ..
    } = ended;
    let answer = match result {
        Some(finished) => apply_finished(finished, cx),
        None => {
            tell_not_written(document, &destination, SAVE_FAILED, cx);
            Err(not_written(&destination, "the save did not run"))
        }
    };
    let saves = cx.global_mut::<Saves>();
    let waiters = saves.queue.settle(ticket);
    let target = SaveTarget::of(&destination);
    let newest = saves.asked.iter().find(|asked| asked.ticket == ticket);
    let newest = newest.map_or(0, |asked| asked.number);
    saves.asked.retain(|asked| {
        asked.document != document || asked.target != target || asked.number > newest
    });
    for done in waiters {
        done(answer.clone(), cx);
    }
    run_waiting(cx);
    answer.is_ok()
}

fn not_written(destination: &Path, why: &str) -> SaveFailure {
    SaveFailure::NotWritten(CommandError::Execution(format!(
        "failed to save {}: {why}",
        destination.display()
    )))
}

fn apply_finished(finished: Finished, cx: &mut App) -> Result<Value, SaveFailure> {
    let Finished {
        save,
        format,
        result,
    } = finished;
    let id = save.plan.document;
    let file = save.plan.destination.clone();
    let written = match result {
        Ok(written) => written,
        Err(why) => {
            save.record_failure(cx);
            return Err(tell_why(id, &file, &why, cx));
        }
    };
    let size = written.bytes.len();
    let is_copy = save.only_leaves_a_copy(cx);
    let StartedSave {
        number,
        plan,
        tab_file,
    } = save;
    let save_as = plan.save_as;
    let completion = completion_of(plan, written.outcome, Some(written.bytes));
    if !is_copy && apply(completion, cx) {
        crate::file_bars::saved(id, cx);
    }
    let files = cx.default_global::<SavesWritten>().0.entry(id).or_default();
    files.insert(SaveTarget::of(&file), number);
    crate::lifecycle::document_saved(id, &file, written.earlier, cx);
    set_file_format(&file, format, cx);
    if let Some(hss) = written.hss {
        after_save(id, &file, tab_file.is_none(), hss.ass, cx);
        tell_local_paths(id, &file, hss.local_paths, cx);
        if let Some(moved) = hss.moved.filter(|_| save_as) {
            tell_unreachable(id, &file, moved, cx);
        }
    }
    Ok(json!({ "bytes": size, "path": file.display().to_string() }))
}

fn tell_why(id: DocumentId, file: &Path, why: &NotWritten, cx: &mut App) -> SaveFailure {
    match why {
        NotWritten::Hss(why, document) => {
            let text = tell_not_saved(id, document, file, why, cx);
            SaveFailure::NotWritten(CommandError::Execution(text.to_string()))
        }
        NotWritten::EncodingNotChosen => tell_encoding_not_chosen(id, file, cx),
        NotWritten::File(error) => {
            tell_not_written(id, file, SAVE_FAILED, cx);
            not_written(file, error)
        }
    }
}

/// The file `id` will have once its saves are over.
pub(crate) fn file_of(id: DocumentId, cx: &App) -> Option<PathBuf> {
    moving_to(id, cx).or_else(|| destination_of(id, None, cx))
}

/// Where a Save as that isn't over yet takes `id`.
pub(crate) fn moving_to(id: DocumentId, cx: &App) -> Option<PathBuf> {
    let saves = cx.try_global::<Saves>()?;
    saves.queue.moving_to(id).map(Path::to_path_buf)
}

/// Whether a change of `file` on disk may be a save of ours that isn't over yet.
pub(crate) fn is_writing(file: &Path, cx: &App) -> bool {
    cx.try_global::<Saves>()
        .is_some_and(|saves| saves.queue.is_writing(file))
}

pub(crate) fn are_over(awaited: &Awaited, cx: &App) -> bool {
    cx.try_global::<Saves>()
        .is_none_or(|saves| saves.is_over(awaited))
}

/// Runs `then` once the awaited saves were written or have failed, at once when there are none.
pub(crate) fn after_saves(awaited: Awaited, then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    if are_over(&awaited, cx) {
        then(cx);
    } else {
        let waiting = &mut cx.global_mut::<Saves>().waiting;
        waiting.push((awaited, Box::new(then)));
    }
}

fn run_waiting(cx: &mut App) {
    loop {
        let saves = cx.global_mut::<Saves>();
        let ready = saves
            .waiting
            .iter()
            .position(|(awaited, _)| saves.is_over(awaited));
        let Some(at) = ready else {
            return;
        };
        let (_, then) = saves.waiting.remove(at);
        then(cx);
    }
}

pub(crate) fn quit_after_saves(cx: &mut App) {
    after_saves(Awaited::All, |cx| cx.quit(), cx);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::rc::Rc;
    use std::sync::mpsc::{Sender, channel};

    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_document::Command;
    use hikari_shell::{
        CommandRegistry, I18nEntity, I18nHandle, WorkspaceEntity, install_shell_globals,
        set_app_log_sink,
    };
    use hikari_subtitle::{Line, SharedLine};

    use super::*;
    use crate::document_commands::save_and_then;

    struct Desk {
        folder: PathBuf,
        workspace: Entity<WorkspaceEntity>,
        answers: Rc<RefCell<Vec<(&'static str, bool)>>>,
        start: Sender<()>,
    }

    impl Desk {
        /// The first save only starts once `start` says so.
        fn new(name: &str, cx: &mut App) -> Self {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            crate::document_commands::register_document_commands(cx);
            crate::lifecycle::register_file_menu(cx);
            let folder = std::env::temp_dir().join(format!("hk-bg-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            let pool = Arc::new(TaskPool::new(1));
            let (start, started) = channel();
            pool.submit(move || {
                let _ = started.recv();
            });
            cx.set_global(TaskPoolGlobal(pool));
            Self {
                folder,
                workspace,
                answers: Rc::default(),
                start,
            }
        }

        fn open(&self, cx: &mut App) -> DocumentId {
            self.workspace.update(cx, |ws, cx| ws.create_new(cx))
        }

        fn type_text(&self, id: DocumentId, text: &str, cx: &mut App) {
            let session = self.workspace.read(cx).session_entity(id).unwrap();
            session.update(cx, |doc, cx| {
                let revision = doc.session().revision();
                let edit = |doc: &mut SubtitleDocument| {
                    let mut line = Line::clone(doc.lines().next().unwrap());
                    line.text = text.as_bytes().to_vec();
                    doc.replace_line(SharedLine::new(line))
                };
                let command = Command::new("Edit", revision, BTreeSet::new(), true, edit);
                doc.run(command, cx).unwrap();
            });
        }

        fn save(&self, id: DocumentId, name: &'static str, to: Option<&str>, cx: &mut App) {
            let answers = Rc::clone(&self.answers);
            let done = move |saved: Result<Value, SaveFailure>, _: &mut App| {
                answers.borrow_mut().push((name, saved.is_ok()));
            };
            let to = to.map(|name| self.folder.join(name));
            save_and_then(id, to, Box::new(done), cx);
        }

        fn text(&self, name: &str) -> String {
            fs::read_to_string(self.folder.join(name)).unwrap_or_default()
        }

        fn file(&self, id: DocumentId, cx: &App) -> Option<PathBuf> {
            destination_of(id, None, cx)
        }

        fn is_dirty(&self, id: DocumentId, cx: &App) -> bool {
            self.workspace.read(cx).session(id, cx).unwrap().is_dirty()
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    fn close_tab(cx: &mut App) -> Value {
        CommandRegistry::dispatch_global("GLOBAL_CLOSE_PAGE", &Value::Null, None, cx).unwrap()
    }

    #[gpui::test]
    fn a_close_waits_for_the_saves_and_the_newest_text_is_in_the_file(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("close", cx);
            let id = desk.open(cx);
            desk.type_text(id, "first", cx);
            desk.save(id, "first", Some("a.ass"), cx);
            desk.type_text(id, "second", cx);
            desk.save(id, "second", Some("b.ass"), cx);
            desk.type_text(id, "third", cx);
            desk.save(id, "third", None, cx);

            assert!(desk.answers.borrow().is_empty());
            assert_eq!(desk.file(id, cx), None);
            assert_eq!(close_tab(cx)["unsaved"], 0, "nothing to ask about yet");
            assert_eq!(close_tab(cx)["unsaved"], 0);
            (desk, id)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(desk.workspace.read(cx).session(id, cx).is_some(), "waits");
            desk.start.send(()).unwrap();
            assert!(drain(cx).is_empty());
            assert_eq!(
                desk.answers.take(),
                [("first", true), ("second", true), ("third", true)]
            );
            assert_eq!(desk.file(id, cx), Some(desk.folder.join("b.ass")));
            assert!(!desk.is_dirty(id, cx));
        });
        cx.run_until_parked();
        assert!(desk.text("a.ass").contains("first"));
        assert!(desk.text("b.ass").contains("third"));
        cx.read(|cx| assert!(desk.workspace.read(cx).session(id, cx).is_none()));
    }

    #[gpui::test]
    fn work_typed_during_a_save_or_lost_by_a_failed_one_stays_unsaved(cx: &mut TestAppContext) {
        let notices = Rc::new(RefCell::new(0));
        let (desk, typing, failing) = cx.update(|cx| {
            let posted = Rc::clone(&notices);
            set_app_log_sink(cx, move |_, _| *posted.borrow_mut() += 1);
            let desk = Desk::new("failed", cx);
            let typing = desk.open(cx);
            desk.type_text(typing, "saved", cx);
            desk.save(typing, "typing", Some("typing.ass"), cx);
            desk.type_text(typing, "typed later", cx);

            let failing = desk.open(cx);
            desk.type_text(failing, "not saved", cx);
            desk.save(failing, "taken", Some("typing.ass"), cx);
            assert_eq!(desk.answers.take(), [("taken", false)]);
            assert_eq!(notices.take(), 1, "the file is about to be another tab's");

            fs::create_dir(desk.folder.join("gone")).unwrap();
            desk.save(failing, "failing", Some("gone/file.ass"), cx);
            fs::remove_dir(desk.folder.join("gone")).unwrap();
            desk.workspace
                .update(cx, |ws, cx| ws.set_active(failing, cx));
            assert_eq!(close_tab(cx)["unsaved"], 0);
            desk.start.send(()).unwrap();
            assert_eq!(drain(cx), [failing]);
            (desk, typing, failing)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(desk.answers.take(), [("typing", true), ("failing", false)]);
            assert_eq!(notices.take(), 1, "one notice for the failed save");
            assert!(desk.text("typing.ass").contains("saved"));
            assert!(desk.is_dirty(typing, cx));
            assert_eq!(desk.file(failing, cx), None);
            assert!(desk.is_dirty(failing, cx), "the close asks and keeps it");
        });
    }
}
