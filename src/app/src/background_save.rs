use std::collections::{HashMap, HashSet};
use std::fs;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::SystemTime;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, Global, Task};
use hikari_ass::{encode_subtitle, with_generator_comment};
use hikari_document::document_files::edited_keys;
use hikari_document::{
    DocumentId, EndedSave, PermitId, RunFn, SaveCompletion, SaveJob, SavePlan, SaveQueue,
    SaveTarget, SaveTicket, SubtitleDocument, SubtitleFormat, WakeFn, WriteOutcome,
    atomic_write_unless, document_with_save_extras,
};
use hikari_hss_session::{LocalPath, MovedPaths};
use hikari_shell::{CommandError, WorkspaceHandle, commit_pending_edits};
use hikari_subtitle::SavePlace;
use hikari_text_encoding::is_wide_text;
use serde_json::{Value, json};

use crate::automation_plugins::formats::set_file_format;
use crate::document_commands::{
    CHANGED_ON_DISK, SAVE_FAILED, SaveFailure, Saved, destination_of, save_target_of,
    tell_encoding_not_chosen, tell_not_written, would_mix_encodings,
};
use crate::drive::ask_drive;
use crate::lifecycle::hss::{
    NotSaved, encode_for_save, tell_local_paths, tell_not_saved, tell_unreachable,
};
use crate::lifecycle::hss_saved::{AssCopy, NoAss, after_save, tell_ass};

const GENERATOR_URL: &[u8] = b"https://hikarisub.org/";
static NEXT_SAVE_PERMIT: AtomicU64 = AtomicU64::new(1);

type Then = Box<dyn FnOnce(&mut App)>;

type Digest = [u8; 20];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Awaited {
    All,
    Of(Vec<DocumentId>),
    Files(Vec<SaveTarget>),
}

/// Without it every save is over when it returns.
#[derive(Clone)]
struct SaveThreads(RunFn);

impl Global for SaveThreads {}

pub(crate) fn install_threads(cx: &mut App) {
    // MUST KILL: each save has a thread of its own, as any of them may hang on a dead network drive.
    cx.set_global(SaveThreads(Arc::new(|save| {
        let _ = thread::Builder::new().name("save".into()).spawn(save);
    })));
}

/// Finding a path's file asks its drive, which may hang, so each path is only asked about once.
#[derive(Default)]
struct KnownTargets {
    found: HashMap<PathBuf, SaveTarget>,
    /// Paths that go by their name until no save runs, as a running one was asked for under that name.
    unanswered: HashSet<PathBuf>,
}

impl Global for KnownTargets {}

pub(crate) fn target_of(file: &Path, cx: &mut App) -> SaveTarget {
    let saves = cx.try_global::<Saves>();
    let is_saving = saves.is_some_and(|saves| !saves.queue.is_idle());
    let known = cx.default_global::<KnownTargets>();
    if let Some(target) = known.found.get(file) {
        return target.clone();
    }
    if is_saving && known.unanswered.contains(file) {
        return SaveTarget::as_named(file);
    }
    let found = ask_drive(file, SaveTarget::of, cx);
    let known = cx.default_global::<KnownTargets>();
    match found {
        Some(target) => {
            known.learn(file, target.clone());
            target
        }
        None => {
            known.unanswered.insert(file.to_path_buf());
            SaveTarget::as_named(file)
        }
    }
}

/// As [`target_of`], but asks the drive again.
pub(crate) fn target_of_now(file: &Path, cx: &mut App) -> SaveTarget {
    let saves = cx.try_global::<Saves>();
    let is_saving = saves.is_some_and(|saves| !saves.queue.is_idle());
    match ask_drive(file, SaveTarget::of, cx) {
        Some(target) => {
            if !is_saving {
                let known = cx.default_global::<KnownTargets>();
                known.learn(file, target.clone());
            }
            target
        }
        None => SaveTarget::as_named(file),
    }
}

impl KnownTargets {
    fn learn(&mut self, file: &Path, target: SaveTarget) {
        self.unanswered.remove(file);
        self.found.insert(file.to_path_buf(), target);
    }
}

/// Set once nobody waits for a save any more, so that it leaves its files alone.
#[derive(Clone, Default)]
pub(crate) struct Stop(Arc<AtomicBool>);

impl Stop {
    fn set(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub(crate) enum NotReplaced {
    Changed,
    Stopped,
    Failed(String),
}

impl From<&Stop> for hikari_hss_generate::Stop {
    fn from(Stop(is_set): &Stop) -> Self {
        Arc::clone(is_set).into()
    }
}

/// Writes `bytes` to `target`, unless it no longer holds `found` once they are on its drive, and gives `found` back.
pub(crate) fn replace(
    target: &Path,
    found: Option<Vec<u8>>,
    bytes: &[u8],
    stop: &Stop,
) -> Result<(WriteOutcome, Option<Vec<u8>>), NotReplaced> {
    let found = Arc::new(found);
    let changed = Arc::new(AtomicBool::new(false));
    let check = {
        let (target, found) = (target.to_path_buf(), Arc::clone(&found));
        let (changed, stop) = (Arc::clone(&changed), stop.clone());
        move |_| {
            if !stop.is_set() && fs::read(&target).ok() != *found {
                changed.store(true, Ordering::Release);
                stop.set();
            }
        }
    };
    match atomic_write_unless(target, bytes, &stop.0, Arc::new(check)) {
        Ok(outcome) if outcome.published() => Ok((outcome, Arc::unwrap_or_clone(found))),
        Ok(_) if changed.load(Ordering::Acquire) => Err(NotReplaced::Changed),
        Ok(WriteOutcome::Cancelled) => Err(NotReplaced::Stopped),
        Ok(outcome) => Err(NotReplaced::Failed(format!("{outcome:?}"))),
        Err(error) => Err(NotReplaced::Failed(format!("{error:?}"))),
    }
}

struct Asked {
    ticket: SaveTicket,
    document: DocumentId,
    target: SaveTarget,
    number: u64,
    limits: SaveLimits,
    stop: Stop,
    /// The `.ass` that is made once this save is over.
    makes_ass: Option<SaveTarget>,
    /// Whether this is that `.ass` itself.
    is_ass: bool,
}

struct Saves {
    queue: SaveQueue<Ended, Saved>,
    asked: Vec<Asked>,
    waiting: Vec<(Awaited, Then)>,
    /// The version of each document that its autosave holds in place of a save that doesn't end.
    given_up: HashMap<DocumentId, u64>,
    written: HashMap<SaveTarget, u64>,
    writes: u64,
    ours: OurWrites,
    in_background: bool,
    quits: bool,
    _wake: Task<()>,
}

impl Global for Saves {}

impl Saves {
    fn is_over(&self, awaited: &Awaited) -> bool {
        match awaited {
            Awaited::Files(files) => !files.iter().any(|file| self.queue.is_awaiting(file)),
            Awaited::All | Awaited::Of(_) => self.awaited(awaited).is_empty(),
        }
    }

    fn awaited(&self, awaited: &Awaited) -> Vec<DocumentId> {
        let mut saving: Vec<DocumentId> = self.queue.saving().collect();
        saving.retain(|id| match awaited {
            Awaited::All => true,
            Awaited::Of(documents) => documents.contains(id),
            Awaited::Files(_) => false,
        });
        saving.sort_unstable();
        saving.dedup();
        saving
    }
}

/// What the saves of a document that aren't settled yet wrote last to each file.
#[derive(Clone, Default)]
struct OurWrites(Arc<Mutex<HashMap<(DocumentId, SaveTarget), Digest>>>);

impl OurWrites {
    fn with<R>(&self, f: impl FnOnce(&mut HashMap<(DocumentId, SaveTarget), Digest>) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

pub(crate) fn digest(bytes: &[u8]) -> Digest {
    sha1_smol::Sha1::from(bytes).digest().bytes()
}

/// What a save may find in the file it replaces.
struct Expected {
    document: DocumentId,
    target: SaveTarget,
    known: Option<Vec<u8>>,
    follows_ours: bool,
    only_new_file: bool,
    ours: OurWrites,
}

impl Expected {
    fn key(&self) -> (DocumentId, SaveTarget) {
        (self.document, self.target.clone())
    }

    fn is_met_by(&self, found: Option<&[u8]>) -> bool {
        let key = self.key();
        let ours = self.ours.with(|ours| ours.get(&key).copied());
        let ours = ours.filter(|_| self.follows_ours);
        if self.known.is_none() && ours.is_none() {
            return !self.only_new_file || found.is_none();
        }
        self.known.is_some() && found == self.known.as_deref()
            || ours.is_some() && found.map(digest) == ours
    }
}

/// The newest save of each document that was written, for each file it went to.
#[derive(Default)]
struct SavesWritten(HashMap<DocumentId, HashMap<SaveTarget, u64>>);

impl Global for SavesWritten {}

/// How a save differs from an ordinary one.
#[derive(Clone, Copy, Default)]
pub(crate) struct SaveLimits {
    /// The file wasn't there when the user agreed, so one that is there now stays.
    pub(crate) only_new_file: bool,
    pub(crate) no_ass_copy: bool,
}

pub(crate) struct StartedSave {
    pub(crate) number: u64,
    pub(crate) limits: SaveLimits,
    pub(crate) plan: SavePlan,
    pub(crate) target: SaveTarget,
    /// The file the tab had when the save started.
    pub(crate) tab_file: Option<PathBuf>,
}

impl StartedSave {
    pub(crate) fn later_one_wrote_its_file(&self, cx: &App) -> bool {
        self.later_saves(cx).any(|file| *file == self.target)
    }

    /// Lets `done` share the answer of a later save to this one's file; gives it back when none is under way.
    pub(crate) fn join_later_one(&self, done: Saved, cx: &mut App) -> Option<Saved> {
        let document = self.plan.document;
        let is_later = |asked: &Asked| {
            asked.document == document && asked.target == self.target && asked.number > self.number
        };
        match cx.has_global::<Saves>().then(|| cx.global_mut::<Saves>()) {
            Some(saves) if saves.asked.iter().any(is_later) => {
                saves.queue.join(document, &self.target, done)
            }
            _ => Some(done),
        }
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

struct SaveWork {
    save: StartedSave,
    version: Option<u64>,
    stop: Stop,
    content: Content,
    expected: Expected,
    known_bytes: Option<Vec<u8>>,
    keeps_earlier: bool,
    ass: Option<AssCopy>,
}

enum Ended {
    Save(Box<Finished>),
    Ass(DocumentId, PathBuf, Result<(), NoAss>),
}

struct Finished {
    save: StartedSave,
    version: Option<u64>,
    format: Option<String>,
    found_target: SaveTarget,
    result: Result<Written, NotWritten>,
}

struct Written {
    outcome: WriteOutcome,
    bytes: Vec<u8>,
    earlier: Option<Vec<u8>>,
    time: Option<SystemTime>,
    hss: Option<HssWritten>,
}

struct HssWritten {
    local_paths: Vec<LocalPath>,
    moved: Option<MovedPaths>,
    ass: Option<(AssCopy, SubtitleDocument)>,
}

enum NotWritten {
    Hss(NotSaved, Box<SubtitleDocument>),
    EncodingNotChosen,
    ChangedOnDisk,
    GivenUp,
    File(String),
}

impl From<NotReplaced> for NotWritten {
    fn from(why: NotReplaced) -> Self {
        match why {
            NotReplaced::Changed => Self::ChangedOnDisk,
            NotReplaced::Stopped => Self::GivenUp,
            NotReplaced::Failed(error) => Self::File(error),
        }
    }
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
            found_target: SaveTarget::of(&self.save.plan.destination),
            save: self.save,
            version: self.version,
            format,
            result,
        }
    }

    fn write_file(&self, target: &Path, bytes: Vec<u8>) -> Result<Written, NotWritten> {
        let found = fs::read(target).ok();
        if !self.expected.is_met_by(found.as_deref()) {
            return Err(NotWritten::ChangedOnDisk);
        }
        let (outcome, found) = replace(target, found, &bytes, &self.stop)?;
        let (key, wrote) = (self.expected.key(), digest(&bytes));
        self.expected.ours.with(|ours| ours.insert(key, wrote));
        Ok(Written {
            outcome,
            bytes,
            earlier: found.filter(|_| self.keeps_earlier),
            time: fs::metadata(target).and_then(|meta| meta.modified()).ok(),
            hss: None,
        })
    }

    fn write(&mut self) -> Result<Written, NotWritten> {
        let plan = &self.save.plan;
        let target = save_target_of(&plan.destination)
            .map_err(|error| NotWritten::File(error.to_string()))?;
        if let Content::Plugin { bytes, .. } = &mut self.content {
            let bytes = mem::take(bytes);
            return self.write_file(&target, bytes);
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
                let mut written = self.write_file(&target, save.bytes)?;
                written.hss = Some(HssWritten {
                    local_paths: save.local_paths,
                    moved: save.moved,
                    ass: self.ass.take().map(|ass| (ass, document)),
                });
                Ok(written)
            }
            None => {
                let bytes = encode_text(plan, &document);
                let source = &plan.snapshot.parts.source;
                if would_mix_encodings(source, &bytes, self.known_bytes.as_deref()) {
                    return Err(NotWritten::EncodingNotChosen);
                }
                self.write_file(&target, bytes)
            }
        }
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
    let threads = cx.try_global::<SaveThreads>().map(|t| Arc::clone(&t.0));
    let in_background = threads.is_some();
    let on_ended: WakeFn = Arc::new(move || {
        let _ = tx.unbounded_send(());
    });
    // MUST KILL: gpui's test scheduler refuses a wake from another thread, so tests call `drain`.
    let on_ended = (!cfg!(test)).then_some(on_ended);
    cx.set_global(Saves {
        queue: SaveQueue::new(threads.unwrap_or_else(|| Arc::new(|save| save())), on_ended),
        asked: Vec::new(),
        waiting: Vec::new(),
        given_up: HashMap::new(),
        written: HashMap::new(),
        writes: 0,
        ours: OurWrites::default(),
        in_background,
        quits: false,
        _wake: wake,
    });
    cx.on_app_quit(|cx| {
        drain_to_quit(cx);
        async {}
    })
    .detach();
}

pub(crate) fn write_in_background(save: StartedSave, content: Content, done: Saved, cx: &mut App) {
    install(cx);
    let plan = &save.plan;
    let (document, destination, save_as) = (plan.document, plan.destination.clone(), plan.save_as);
    let is_wide = is_wide_text(&plan.snapshot.parts.source);
    let (number, target, limits) = (save.number, save.target.clone(), save.limits);
    let known = |cx: &App| {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        workspace.known_bytes(document).map(<[u8]>::to_vec)
    };
    let owns = destination_of(document, None, cx)
        .is_some_and(|file| file == destination || target_of(&file, cx) == target);
    let saves = cx.global::<Saves>();
    let expected = Expected {
        document,
        target: target.clone(),
        known: owns.then(|| known(cx)).flatten(),
        follows_ours: saves.queue.is_saving_to(document, &target),
        only_new_file: save.limits.only_new_file,
        ours: saves.ours.clone(),
    };
    let known_bytes = is_wide.then(|| known(cx)).flatten();
    let ass = (!save.limits.no_ass_copy)
        .then(|| AssCopy::wanted(document, &destination, cx))
        .flatten();
    let targets = vec![target.clone()];
    let makes_ass = ass.as_ref().map(|ass| target_of(&ass.path(), cx));
    let stop = Stop::default();
    let holds_document = matches!(content, Content::Own);
    let work = SaveWork {
        version: holds_document.then(|| version_of(document, cx)).flatten(),
        stop: stop.clone(),
        ass,
        expected,
        keeps_earlier: crate::lifecycle::keeps_earlier_saves(cx),
        known_bytes,
        content,
        save,
    };
    let saves = cx.global_mut::<Saves>();
    saves.given_up.remove(&document);
    let older_copies = saves.asked.iter().filter(|asked| {
        asked.is_ass && asked.document == document && Some(&asked.target) == makes_ass.as_ref()
    });
    older_copies.for_each(|copy| copy.stop.set());
    let in_background = saves.in_background;
    let ticket = saves.queue.ask(SaveJob {
        document,
        destination,
        targets,
        save_as,
        is_copy: false,
        work: Box::new(move || Ended::Save(Box::new(work.run()))),
        waiter: done,
    });
    saves.asked.push(Asked {
        ticket,
        document,
        target,
        number,
        limits,
        stop,
        makes_ass,
        is_ass: false,
    });
    if in_background {
        if is_held_back(ticket, cx) {
            crate::lifecycle::offer_to_save_elsewhere(document, ticket, cx);
        }
        finish_ended(cx);
    } else {
        drain(cx);
    }
}

/// Makes the `.ass` beside a saved `.hss`, unless a later save does.
fn make_ass(
    document: DocumentId,
    number: u64,
    ass: AssCopy,
    content: SubtitleDocument,
    cx: &mut App,
) {
    let path = ass.path();
    let target = target_of(&path, cx);
    let saves = cx.global_mut::<Saves>();
    let is_later = |asked: &Asked| {
        asked.document == document
            && asked.number > number
            && asked.makes_ass.as_ref() == Some(&target)
    };
    if saves.asked.iter().any(is_later) {
        return;
    }
    let stop = Stop::default();
    let work = {
        let stop = stop.clone();
        move || {
            let file = ass.hss().to_path_buf();
            let write = AssertUnwindSafe(|| ass.write(&content, &stop));
            let written = catch_unwind(write).unwrap_or(Err(NoAss::NotWritten));
            Ended::Ass(document, file, written)
        }
    };
    let ticket = saves.queue.ask(SaveJob {
        document,
        destination: path,
        targets: vec![target.clone()],
        save_as: false,
        is_copy: true,
        work: Box::new(work),
        waiter: Box::new(|_, _| ()),
    });
    saves.asked.push(Asked {
        ticket,
        document,
        target,
        number,
        limits: SaveLimits::default(),
        stop,
        makes_ass: None,
        is_ass: true,
    });
}

/// As [`drain`], for an exit that can't be put off: an `.ass` that isn't made yet stays as it was.
pub(crate) fn drain_to_quit(cx: &mut App) -> Vec<DocumentId> {
    if let Some(saves) = cx.try_global::<Saves>() {
        let copies = saves.asked.iter().filter(|asked| asked.is_ass);
        copies.for_each(|copy| copy.stop.set());
        cx.global_mut::<Saves>().quits = true;
    }
    drain(cx)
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

/// Waits for the saves that weren't given up, and gives the documents that weren't saved or still wait.
pub(crate) fn drain(cx: &mut App) -> Vec<DocumentId> {
    let mut failed = Vec::new();
    while cx.has_global::<Saves>() {
        let queue = &mut cx.global_mut::<Saves>().queue;
        let Some(ended) = queue.wait_for_next() else {
            failed.extend(queue.saving());
            break;
        };
        if matches!(ended.result, Some(Ended::Ass(..))) {
            finish(ended, cx);
            continue;
        }
        let document = ended.document;
        failed.retain(|&id| id != document);
        if !finish(ended, cx) {
            failed.push(document);
        }
    }
    failed
}

fn finish(ended: EndedSave<Ended>, cx: &mut App) -> bool {
    let EndedSave {
        ticket,
        document,
        destination,
        result,
        ..
    } = ended;
    let answer = match result {
        Some(Ended::Save(finished)) => apply_finished(*finished, cx),
        Some(Ended::Ass(id, hss, written)) => {
            if written.is_ok() {
                record_write(target_of(&destination, cx), cx);
            }
            tell_ass(id, &hss, written, cx);
            Ok(Value::Null)
        }
        None => {
            tell_not_written(document, &destination, SAVE_FAILED, cx);
            Err(not_written(&destination, "the save did not run"))
        }
    };
    let saves = cx.global_mut::<Saves>();
    let waiters = saves.queue.settle(ticket);
    let settled = saves.asked.iter().position(|asked| asked.ticket == ticket);
    if let Some(at) = settled {
        let settled = saves.asked.remove(at);
        saves.asked.retain(|asked| {
            asked.document != document
                || asked.target != settled.target
                || asked.number > settled.number
        });
    }
    if !saves.queue.is_saving(document) {
        saves.given_up.remove(&document);
        saves
            .ours
            .with(|ours| ours.retain(|(id, _), _| *id != document));
    }
    crate::file_bars::check_external_change(cx);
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
        version,
        format,
        found_target,
        result,
    } = finished;
    cx.default_global::<KnownTargets>()
        .learn(&save.plan.destination, found_target);
    let id = save.plan.document;
    let file = save.plan.destination.clone();
    let written = match result {
        Ok(written) => written,
        Err(why) => {
            let limits = save.limits;
            save.record_failure(cx);
            return Err(tell_why(id, &file, &why, limits, cx));
        }
    };
    let size = written.bytes.len();
    let is_copy = save.only_leaves_a_copy(cx);
    let StartedSave {
        number,
        plan,
        target,
        tab_file,
        ..
    } = save;
    let save_as = plan.save_as;
    let completion = completion_of(plan, written.outcome, Some(written.bytes));
    if !is_copy && apply(completion, cx) {
        crate::file_bars::saved(id, written.time, cx);
    }
    let files = cx.default_global::<SavesWritten>().0.entry(id).or_default();
    files.insert(target.clone(), number);
    record_write(target, cx);
    crate::lifecycle::document_saved(id, &file, written.earlier, cx);
    if version.is_some() && cx.global::<Saves>().given_up.get(&id) == version.as_ref() {
        crate::lifecycle::discard_autosave(id, cx);
    }
    set_file_format(&file, format, cx);
    if let Some(hss) = written.hss {
        after_save(id, &file, tab_file.is_none() && hss.ass.is_none(), cx);
        if let Some((ass, content)) = hss.ass
            && !cx.global::<Saves>().quits
        {
            make_ass(id, number, ass, content, cx);
        }
        tell_local_paths(id, &file, hss.local_paths, cx);
        if let Some(moved) = hss.moved.filter(|_| save_as) {
            tell_unreachable(id, &file, moved, cx);
        }
    }
    Ok(json!({ "bytes": size, "path": file.display().to_string() }))
}

fn tell_why(
    id: DocumentId,
    file: &Path,
    why: &NotWritten,
    limits: SaveLimits,
    cx: &mut App,
) -> SaveFailure {
    match why {
        NotWritten::Hss(why, document) => {
            let text = tell_not_saved(id, document, file, why, cx);
            SaveFailure::NotWritten(CommandError::Execution(text.to_string()))
        }
        NotWritten::EncodingNotChosen => tell_encoding_not_chosen(id, file, cx),
        NotWritten::ChangedOnDisk => {
            let is_open = destination_of(id, None, cx).as_deref() == Some(file);
            if is_open {
                crate::file_bars::found_changed(id, cx);
            }
            let why = if limits.only_new_file && !is_open {
                "hss-file-appeared"
            } else {
                CHANGED_ON_DISK
            };
            tell_not_written(id, file, why, cx);
            not_written(file, "it was changed on disk")
        }
        NotWritten::GivenUp => SaveFailure::GivenUp,
        NotWritten::File(error) => {
            tell_not_written(id, file, SAVE_FAILED, cx);
            not_written(file, error)
        }
    }
}

pub(crate) fn file_of(id: DocumentId, cx: &App) -> Option<PathBuf> {
    moving_to(id, cx).or_else(|| destination_of(id, None, cx))
}

pub(crate) fn moving_to(id: DocumentId, cx: &App) -> Option<PathBuf> {
    let saves = cx.try_global::<Saves>()?;
    saves.queue.moving_to(id).map(Path::to_path_buf)
}

/// The limits of the save that takes `id` to [`moving_to`].
pub(crate) fn limits_of_move(id: DocumentId, cx: &mut App) -> Option<SaveLimits> {
    let target = target_of(&moving_to(id, cx)?, cx);
    let mut asked = cx.try_global::<Saves>()?.asked.iter();
    let is_move = |asked: &&Asked| asked.document == id && asked.target == target;
    asked.rfind(is_move).map(|asked| asked.limits)
}

pub(crate) fn is_writing(file: &Path, cx: &mut App) -> bool {
    let target = target_of(file, cx);
    cx.try_global::<Saves>()
        .is_some_and(|saves| saves.queue.is_writing(&target))
}

fn record_write(target: SaveTarget, cx: &mut App) {
    let saves = cx.global_mut::<Saves>();
    saves.writes += 1;
    saves.written.insert(target, saves.writes);
}

/// How many files saves have written so far, for [`was_written_since`].
pub(crate) fn writes_so_far(cx: &App) -> u64 {
    cx.try_global::<Saves>().map_or(0, |saves| saves.writes)
}

pub(crate) fn was_written_since(file: &Path, writes: u64, cx: &mut App) -> bool {
    let target = target_of(file, cx);
    cx.try_global::<Saves>().is_some_and(|saves| {
        saves.queue.is_awaiting(&target)
            || saves.written.get(&target).is_some_and(|&at| at > writes)
    })
}

pub(crate) fn once_written(file: &Path, then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let target = target_of(file, cx);
    after_saves(Awaited::Files(vec![target]), then, cx);
}

pub(crate) fn saving(awaited: &Awaited, cx: &App) -> Vec<DocumentId> {
    cx.try_global::<Saves>()
        .map_or_else(Vec::new, |saves| saves.awaited(awaited))
}

/// Stops waiting for each of `documents` once its text is kept as an autosave; one that can't be kept is told about.
pub(crate) fn give_up(documents: &[DocumentId], cx: &mut App) {
    commit_pending_edits(cx);
    for &id in documents {
        let saves = cx.try_global::<Saves>();
        if saves.is_some_and(|saves| saves.queue.only_makes_copies(id)) {
            leave_behind(id, true, cx);
            continue;
        }
        cx.spawn(async move |cx| {
            let kept = crate::lifecycle::keep_as_autosave(id, cx).await;
            cx.update(|cx| match kept {
                _ if are_over(&Awaited::Of(vec![id]), cx) => {}
                Some(version) => {
                    cx.global_mut::<Saves>().given_up.insert(id, version);
                    leave_behind(id, true, cx);
                }
                None => crate::lifecycle::tell_not_kept(id, cx),
            });
        })
        .detach();
    }
}

/// Lets the saves of `document` that wait go on without the one that runs.
pub(crate) fn leave_running_save(document: DocumentId, cx: &mut App) {
    leave_behind(document, false, cx);
}

fn leave_behind(document: DocumentId, waiting_too: bool, cx: &mut App) {
    let saves = cx.global_mut::<Saves>();
    let left = saves.queue.leave_behind(document, waiting_too);
    saves.asked.retain(|asked| {
        let is_left = left.tickets.contains(&asked.ticket);
        if is_left {
            asked.stop.set();
        }
        !is_left
    });
    for done in left.waiters {
        done(Err(SaveFailure::GivenUp), cx);
    }
    run_waiting(cx);
}

/// Whether the save would run if the document's earlier one were given up.
pub(crate) fn is_held_back(ticket: SaveTicket, cx: &App) -> bool {
    cx.try_global::<Saves>()
        .is_some_and(|saves| saves.queue.is_held_back_by_its_document(ticket))
}

pub(crate) fn version_of(id: DocumentId, cx: &App) -> Option<u64> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    Some(workspace.session(id, cx)?.version())
}

pub(crate) fn is_given_up(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<Saves>()
        .is_some_and(|saves| saves.given_up.contains_key(&id))
}

/// Whether the autosave of a document that was given up still holds all of its text.
pub(crate) fn is_left_to_its_autosave(id: DocumentId, cx: &App) -> bool {
    let saves = cx.try_global::<Saves>();
    let version = saves.and_then(|saves| saves.given_up.get(&id).copied());
    version.is_some() && version == version_of(id, cx)
}

/// Runs a `change` that leaves the text of `id` as it is, so an autosave that holds the text still does.
pub(crate) fn change_format(id: DocumentId, change: impl FnOnce(&mut App), cx: &mut App) {
    let is_kept = is_left_to_its_autosave(id, cx);
    change(cx);
    if let Some(version) = version_of(id, cx).filter(|_| is_kept) {
        cx.global_mut::<Saves>().given_up.insert(id, version);
    }
}

pub(crate) fn are_over(awaited: &Awaited, cx: &App) -> bool {
    cx.try_global::<Saves>()
        .is_none_or(|saves| saves.is_over(awaited))
}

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
    crate::windows::begin_quit(cx);
    after_saves(Awaited::All, |cx| cx.quit(), cx);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::rc::Rc;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_document::Command;
    use hikari_settings::{Defaults, WindowId, ids};
    use hikari_shell::{
        CommandRegistry, I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, WorkspaceEntity,
        install_shell_globals, set_app_log_sink,
    };
    use hikari_subtitle::{Line, SharedLine};
    use hikari_task_pool::TaskPool;

    use super::*;
    use crate::background_open::tests::{load_in_background, wait_for_files};
    use crate::document_commands::save_and_then;

    /// Runs one save after the other, the first once `started` says so.
    fn hold_saves_until(started: Receiver<()>, cx: &mut App) {
        let pool = TaskPool::new(1);
        pool.submit(move || {
            let _ = started.recv();
        });
        cx.set_global(SaveThreads(Arc::new(move |save| pool.submit(save))));
    }

    /// Keeps the only save thread busy until something is sent.
    pub(crate) fn hold_saves(cx: &App) -> Sender<()> {
        let (start, started) = channel();
        (cx.global::<SaveThreads>().0)(Box::new(move || {
            let _ = started.recv();
        }));
        start
    }

    pub(crate) struct Desk {
        pub(crate) folder: PathBuf,
        pub(crate) workspace: Entity<WorkspaceEntity>,
        pub(crate) answers: Rc<RefCell<Vec<(&'static str, bool)>>>,
        pub(crate) start: Sender<()>,
    }

    impl Desk {
        /// The first save only starts once `start` says so.
        pub(crate) fn new(name: &str, cx: &mut App) -> Self {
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
            let (start, started) = channel();
            hold_saves_until(started, cx);
            crate::file_bars::install(cx);
            Self {
                folder,
                workspace,
                answers: Rc::default(),
                start,
            }
        }

        pub(crate) fn open(&self, cx: &mut App) -> DocumentId {
            self.workspace.update(cx, |ws, cx| ws.create_new(cx))
        }

        pub(crate) fn type_text(&self, id: DocumentId, text: &str, cx: &mut App) {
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

        pub(crate) fn save(
            &self,
            id: DocumentId,
            name: &'static str,
            to: Option<&str>,
            cx: &mut App,
        ) {
            let answers = Rc::clone(&self.answers);
            let done = move |saved: Result<Value, SaveFailure>, _: &mut App| {
                answers.borrow_mut().push((name, saved.is_ok()));
            };
            let to = to.map(|name| self.folder.join(name));
            save_and_then(id, to, Box::new(done), cx);
        }

        pub(crate) fn text(&self, name: &str) -> String {
            fs::read_to_string(self.folder.join(name)).unwrap_or_default()
        }

        pub(crate) fn file(&self, id: DocumentId, cx: &App) -> Option<PathBuf> {
            destination_of(id, None, cx)
        }

        pub(crate) fn is_dirty(&self, id: DocumentId, cx: &App) -> bool {
            self.workspace.read(cx).session(id, cx).unwrap().is_dirty()
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    pub(crate) fn close_tab(cx: &mut App) -> Value {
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
    fn a_saved_ass_names_hikarisub_in_place_of_its_earlier_generator(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("generator", cx);
            desk.start.send(()).unwrap();
            desk.workspace.update(cx, |workspace, _| {
                workspace.set_generator_version(Some(b"1.2.3".to_vec()));
            });
            let source = "[Script Info]\n; Script generated by Aegisub 3.4.2\n\
                ; http://www.aegisub.org/\n; kept\nScriptType: v4.00+\n\n[Events]\n\
                Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Abc\n";
            let file = desk.folder.join("ep.ass");
            fs::write(&file, source).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            desk.type_text(id, "edited", cx);
            desk.save(id, "saved", None, cx);
            assert!(drain(cx).is_empty());
            assert_eq!(desk.answers.take(), [("saved", true)]);
            let saved = desk.text("ep.ass");
            let header = "[Script Info]\n; Script generated by HikariSub v1.2.3\n\
                ; https://hikarisub.org/\n; kept\nScriptType";
            assert!(saved.starts_with(header), "{saved}");
            assert!(saved.contains(",,edited"));
        });
    }

    #[gpui::test]
    fn a_hss_is_saved_before_its_ass_is_made_and_a_quit_makes_none(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("ass-after", cx);
            desk.start.send(()).unwrap();
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings.clone()));
            settings.update(cx, |settings, cx| {
                let on = settings.set(ids::DOCUMENTS_ALSO_WRITE_ASS, true, cx);
                on.unwrap();
            });
            let source = "HikariSub Source 1\n\n[style Default]\nfont: 40 Arial\n\n\
                @aaaaaaaa 0 1\nstyle: Default\n> Abc\n";
            let file = desk.folder.join("ep.hss");
            fs::write(&file, source).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();

            let go = hold_saves(cx);
            desk.type_text(id, "first", cx);
            desk.save(id, "first", None, cx);
            let hold_ass = hold_saves(cx);
            go.send(()).unwrap();
            let saved = cx.global_mut::<Saves>().queue.wait_for_next().unwrap();
            assert!(finish(saved, cx));
            assert_eq!(desk.answers.take(), [("first", true)]);
            assert!(!desk.is_dirty(id, cx) && !are_over(&Awaited::All, cx));
            assert!(!desk.folder.join("ep.ass").exists());
            hold_ass.send(()).unwrap();
            drain(cx);
            assert!(desk.text("ep.ass").contains("first"));

            desk.type_text(id, "last", cx);
            desk.save(id, "last", None, cx);
            assert_eq!(drain_to_quit(cx), []);
            assert!(desk.text("ep.hss").contains("last"));
            assert!(desk.text("ep.ass").contains("first"));
        });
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

    #[gpui::test]
    fn a_save_that_waited_never_replaces_what_another_program_wrote(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("foreign", cx);
            let id = desk.open(cx);
            let _ = desk.start.send(());
            desk.save(id, "new", Some("a.ass"), cx);
            drain(cx);
            assert_eq!(desk.answers.take(), [("new", true)]);

            let start = hold_saves(cx);
            desk.type_text(id, "first", cx);
            desk.save(id, "first", None, cx);
            desk.type_text(id, "second", cx);
            desk.save(id, "second", None, cx);
            fs::write(desk.folder.join("a.ass"), "theirs").unwrap();
            start.send(()).unwrap();
            drain(cx);
            assert_eq!(desk.answers.take(), [("first", false), ("second", false)]);
            assert_eq!(desk.text("a.ass"), "theirs");
            assert!(desk.is_dirty(id, cx));
            assert!(crate::file_bars::changed_on_disk(id, cx));
        });
    }

    /// Gives `documents` up and waits for the answers of their autosaves.
    pub(crate) fn give_up_and_wait(documents: &[DocumentId], cx: &mut TestAppContext) {
        cx.update(|cx| give_up(documents, cx));
        cx.run_until_parked();
        cx.update(crate::lifecycle::wait_for_autosaves);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }

    /// The next save hangs until `desk.start` says so. Others run at once.
    pub(crate) fn hang_next_save(desk: &mut Desk, cx: &mut App) {
        let (start, started) = channel();
        desk.start = start;
        let hangs = Mutex::new(Some(started));
        cx.set_global(SaveThreads(Arc::new(move |save| {
            let started = hangs.lock().unwrap().take();
            thread::spawn(move || {
                if let Some(started) = started {
                    let _ = started.recv();
                }
                save();
            });
        })));
    }

    /// A document of `desk` whose first save, to `dead.ass`, hangs until `desk.start` says so. Others run at once.
    fn hanging(name: &str, cx: &mut TestAppContext) -> (Desk, DocumentId) {
        let (desk, id) = cx.update(|cx| {
            let mut desk = Desk::new(name, cx);
            hang_next_save(&mut desk, cx);
            crate::lifecycle::install_autosave(&desk.folder.join("user"), cx);
            let id = desk.open(cx);
            desk.type_text(id, "sent to a dead drive", cx);
            desk.save(id, "hangs", Some("dead.ass"), cx);
            (desk, id)
        });
        (desk, id)
    }

    #[gpui::test]
    fn a_close_without_a_save_that_hangs_keeps_the_text_as_an_autosave(cx: &mut TestAppContext) {
        let (desk, id) = hanging("hangs", cx);
        cx.update(|cx| desk.type_text(id, "typed after that", cx));
        give_up_and_wait(&[id], cx);
        assert_eq!(desk.answers.take(), [("hangs", false)]);

        cx.update(|cx| {
            desk.type_text(id, "typed last", cx);
            desk.save(id, "again", Some("dead.ass"), cx);
            assert_eq!(saving(&Awaited::All, cx), [id], "can be given up again");
            assert_eq!(close_tab(cx)["unsaved"], 0);
        });
        give_up_and_wait(&[id], cx);
        cx.update(|cx| {
            assert_eq!(desk.answers.take(), [("again", false)]);
            assert!(desk.workspace.read(cx).session(id, cx).is_none());
            assert!(drain(cx).is_empty(), "an exit doesn't wait for it either");
            let kept = crate::lifecycle::autosaved_texts(cx);
            assert_eq!(kept.len(), 1);
            assert!(kept[0].contains("typed last"));
            desk.start.send(()).unwrap();
        });
    }

    #[gpui::test]
    fn a_tab_stays_open_when_its_text_cannot_be_kept_as_an_autosave(cx: &mut TestAppContext) {
        let notices = Rc::new(RefCell::new(0));
        let (desk, id) = hanging("not-kept", cx);
        cx.update(|cx| {
            let posted = Rc::clone(&notices);
            set_app_log_sink(cx, move |_, _| *posted.borrow_mut() += 1);
            let recovery = desk.folder.join("user").join("recovery");
            fs::remove_dir_all(&recovery).unwrap();
            fs::write(&recovery, "in the way").unwrap();
            assert_eq!(close_tab(cx)["unsaved"], 0);
        });
        for _ in 0..2 {
            give_up_and_wait(&[id], cx);
            cx.update(|cx| {
                assert!(desk.workspace.read(cx).session(id, cx).is_some());
                assert_eq!(saving(&Awaited::All, cx), [id]);
                assert_eq!(notices.take(), 1);
            });
        }
        desk.start.send(()).unwrap();
        cx.update(drain);
    }

    #[gpui::test]
    fn a_save_as_goes_on_without_the_save_that_hangs_and_that_one_writes_nothing(
        cx: &mut TestAppContext,
    ) {
        let (desk, id) = hanging("elsewhere", cx);
        cx.update(|cx| {
            desk.type_text(id, "to safety", cx);
            desk.save(id, "local", Some("local.ass"), cx);
            leave_running_save(id, cx);
            drain(cx);
            assert_eq!(desk.answers.take(), [("hangs", false), ("local", true)]);
            assert!(desk.text("local.ass").contains("to safety"));
            assert_eq!(desk.file(id, cx), Some(desk.folder.join("local.ass")));

            desk.start.send(()).unwrap();
            let ended = loop {
                let mut ended = cx.global_mut::<Saves>().queue.poll();
                if let Some(ended) = ended.pop() {
                    break ended;
                }
                thread::yield_now();
            };
            assert!(!finish(ended, cx));
            assert!(!desk.folder.join("dead.ass").exists());
            assert_eq!(desk.file(id, cx), Some(desk.folder.join("local.ass")));
            assert!(!desk.is_dirty(id, cx));
        });
    }

    #[test]
    fn a_file_another_program_wrote_meanwhile_is_not_replaced() {
        let file = std::env::temp_dir().join(format!("hk-bg-replace-{}", std::process::id()));
        fs::write(&file, "theirs").unwrap();
        let stop = Stop::default();
        let replaced = replace(&file, Some(b"read before".to_vec()), b"ours", &stop);
        assert!(matches!(replaced, Err(NotReplaced::Changed)));
        assert_eq!(fs::read(&file).unwrap(), b"theirs");
        fs::remove_file(&file).unwrap();
    }

    #[gpui::test]
    fn a_reload_during_a_save_reads_what_the_save_wrote(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| gpui::Empty);
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("reload", cx);
            load_in_background(1, cx);
            window
                .update(cx, |_, window, cx| {
                    hikari_shell::register_shell_window(window, cx)
                })
                .unwrap();
            let id = desk.open(cx);
            assert_eq!(desk.workspace.read(cx).window_of(id), Some(WindowId(0)));
            desk.workspace.update(cx, |ws, cx| {
                fs::write(desk.folder.join("a.ass"), "[Events]\n").unwrap();
                ws.set_destination(id, Some(desk.folder.join("a.ass")), cx);
            });
            desk.type_text(id, "just saved", cx);
            desk.save(id, "saved", None, cx);
            CommandRegistry::dispatch_global("app.file_bars.reload", &Value::Null, None, cx)
                .unwrap();
            desk.start.send(()).unwrap();
            drain(cx);
            assert_eq!(desk.answers.take(), [("saved", true)]);
            (desk, id)
        });
        wait_for_files(cx);
        cx.update(|cx| {
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            let first = session.document().lines().next().unwrap();
            assert_eq!(first.text.as_slice(), b"just saved");
            assert_eq!(session.history_size(), 1, "the file was read again");
        });
    }
}
