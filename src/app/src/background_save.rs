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
    SaveTicket, SubtitleDocument, SubtitleFormat, WriteOutcome, atomic_write,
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
    let pool = cx
        .try_global::<TaskPoolGlobal>()
        .map_or_else(|| Arc::new(TaskPool::new(0)), |pool| Arc::clone(&pool.0));
    let on_ended = Arc::new(move || {
        let _ = tx.unbounded_send(());
    });
    cx.set_global(Saves {
        queue: SaveQueue::new(pool, Some(on_ended)),
        asked: Vec::new(),
        waiting: Vec::new(),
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
    finish_ended(cx);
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
