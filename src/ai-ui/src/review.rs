use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, Task};
use hikari_ai::ai_review::{
    AiReview, FileChange, ItemKind, KeepFileResult, ReviewChange, ReviewDisk, ReviewItem,
    ReviewSessions, ReviewTarget,
};
use hikari_ai::features::AiFeatures;
use hikari_ai::file_diff::{FILE_DIFF_DEFAULT_CONTEXT, FileDiff, FileDiffKind, file_diff};
use hikari_ai::review_controller::{ReviewController, ReviewSubscription};
use hikari_document::{
    DocumentId, DocumentSession, LineId, Selection, SessionDiff, SubtitleDocument, atomic_write,
};
use hikari_shell::{
    ActiveDocumentChanged, AiSteps, AiStepsHandle, DocumentSessionChanged, DocumentSessionEntity,
    LinesToReview, LinesToReviewHandle, WaitingLine, WorkspaceChanged, WorkspaceEntity,
    WorkspaceHandle,
};

pub const PANEL_REVIEW: &str = "Review";
const SHORT_TEXT_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewItemTitle {
    DeletedLine,
    Line,
    LineAt(usize),
    NewLineAt(usize),
    Style(String),
    Info(String),
    Attachment(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewItemDetail {
    Text(String),
    Deleted,
    New,
    Removed,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewItemRow {
    pub item: usize,
    pub title: ReviewItemTitle,
    pub detail: ReviewItemDetail,
    pub edited_since: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewChangeRow {
    pub change: u64,
    pub caller: String,
    pub child: bool,
    pub name: String,
    pub items: Vec<ReviewItemRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewFileDetail {
    ChangedBytes(usize),
    NewBytes(usize),
    NewLines(usize),
    Changed { added: usize, removed: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFileRow {
    pub file: u64,
    pub caller: String,
    pub path: String,
    pub is_new: bool,
    pub detail: ReviewFileDetail,
    pub changed_on_disk: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewTurnRow {
    pub turn: u64,
    pub number: usize,
    pub label: String,
    pub restorable: bool,
    pub changes: Vec<ReviewChangeRow>,
    pub files: Vec<ReviewFileRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewElsewhereRow {
    pub document: DocumentId,
    pub title: String,
    pub waiting: usize,
}

/// What the Review panel lists: the target tab's turns, newest first, and the other tabs with
/// waiting changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewRows {
    pub turns: Vec<ReviewTurnRow>,
    pub elsewhere: Vec<ReviewElsewhereRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCurrent {
    pub caller: String,
    pub name: String,
    pub index: usize,
    pub count: usize,
    pub edited_since: bool,
    pub inserted: bool,
    pub before: String,
    pub now: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCheckpointRow {
    pub title: String,
    pub lines: usize,
    pub others: usize,
    pub edited_since: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewCheckpoint {
    pub documents: Vec<ReviewCheckpointRow>,
    pub files: usize,
    pub files_changed_since: usize,
}

impl ReviewCheckpoint {
    pub fn edited_since(&self) -> usize {
        self.documents.iter().map(|d| d.edited_since).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.documents.is_empty() && self.files == 0
    }
}

pub struct ReviewDocument<'a> {
    pub id: DocumentId,
    pub title: String,
    pub current: &'a SubtitleDocument,
    pub marks: &'a DocumentMarks,
}

#[derive(Debug, Clone, Copy)]
struct Mark {
    oldest: (u64, usize),
    newest: u64,
    edited_since: bool,
}

/// One document's waiting changes, read once for each state of the document and the review.
#[derive(Debug, Default)]
pub struct DocumentMarks {
    marks: BTreeMap<LineId, Mark>,
    in_row_order: Vec<LineId>,
    off_grid_changes: Vec<u64>,
    pending: HashMap<(u64, usize), bool>,
    by_child: Vec<(String, usize)>,
}

impl DocumentMarks {
    pub fn of(review: &AiReview, document: DocumentId, session: &DocumentSession) -> Self {
        let mut out = Self::default();
        let changes: HashMap<u64, &ReviewChange> = review
            .changes(document)
            .into_iter()
            .map(|change| (change.id, change))
            .collect();
        for p in review.pending(document, session) {
            out.pending.insert((p.change, p.item), p.edited_since);
            let Some(change) = changes.get(&p.change) else {
                continue;
            };
            let item = &change.items[p.item];
            if item.kind != ItemKind::Line || item.after.is_none() {
                out.off_grid_changes.push(p.change);
                continue;
            }
            let mark = out.marks.entry(item.line).or_insert(Mark {
                oldest: (p.change, p.item),
                newest: p.change,
                edited_since: false,
            });
            mark.edited_since |= p.edited_since;
            mark.newest = p.change;
        }
        out.in_row_order = out.marks.keys().copied().collect();
        out.in_row_order
            .sort_by_key(|line| session.document().row(*line));
        out.count_by_child(review, &changes);
        out
    }

    fn count_by_child(&mut self, review: &AiReview, changes: &HashMap<u64, &ReviewChange>) {
        let child_turns: HashSet<u64> = review
            .turns()
            .iter()
            .filter(|turn| turn.parent != 0)
            .map(|turn| turn.id)
            .collect();
        if child_turns.is_empty() {
            return;
        }
        let mut by_child: BTreeMap<&str, usize> = BTreeMap::new();
        let on_lines = self.marks.values().map(|mark| mark.newest);
        for id in on_lines.chain(self.off_grid_changes.iter().copied()) {
            if let Some(change) = changes.get(&id)
                && child_turns.contains(&change.turn)
            {
                *by_child.entry(&change.caller).or_default() += 1;
            }
        }
        self.by_child = by_child
            .into_iter()
            .map(|(caller, count)| (caller.to_owned(), count))
            .collect();
    }

    fn waiting_lines(&self, review: &AiReview) -> HashMap<LineId, WaitingLine> {
        let changes: HashMap<u64, &ReviewChange> = review
            .documents()
            .into_iter()
            .flat_map(|document| review.changes(document))
            .map(|change| (change.id, change))
            .collect();
        let waiting = |(line, mark): (&LineId, &Mark)| {
            let (change, item) = mark.oldest;
            let before = changes.get(&change)?.items[item].before.clone();
            let edited_since = mark.edited_since;
            Some((
                *line,
                WaitingLine {
                    before,
                    edited_since,
                },
            ))
        };
        self.marks.iter().filter_map(waiting).collect()
    }

    pub fn waiting(&self) -> usize {
        self.marks.len() + self.off_grid_changes.len()
    }
}

fn short_text(bytes: &[u8]) -> String {
    let full = String::from_utf8_lossy(bytes);
    if full.chars().count() > SHORT_TEXT_CHARS {
        let mut out: String = full.chars().take(SHORT_TEXT_CHARS - 1).collect();
        out.push('…');
        out
    } else {
        full.into_owned()
    }
}

fn item_title(item: &ReviewItem, row: Option<usize>) -> ReviewItemTitle {
    match item.kind {
        ItemKind::Line if item.after.is_none() => ReviewItemTitle::DeletedLine,
        ItemKind::Line => match row {
            None => ReviewItemTitle::Line,
            Some(row) if item.before.is_some() => ReviewItemTitle::LineAt(row),
            Some(row) => ReviewItemTitle::NewLineAt(row),
        },
        ItemKind::Style => ReviewItemTitle::Style(String::from_utf8_lossy(&item.key).into_owned()),
        ItemKind::Info => ReviewItemTitle::Info(String::from_utf8_lossy(&item.key).into_owned()),
        ItemKind::Attachment => {
            ReviewItemTitle::Attachment(String::from_utf8_lossy(&item.key).into_owned())
        }
    }
}

fn item_detail(item: &ReviewItem) -> ReviewItemDetail {
    match item.kind {
        ItemKind::Line => item
            .after
            .as_ref()
            .or(item.before.as_ref())
            .map_or(ReviewItemDetail::None, |l| {
                ReviewItemDetail::Text(short_text(&l.text))
            }),
        ItemKind::Style if item.style_after.is_none() => ReviewItemDetail::Deleted,
        ItemKind::Style if item.style_before.is_none() => ReviewItemDetail::New,
        ItemKind::Style => ReviewItemDetail::None,
        ItemKind::Info => item
            .info_after
            .as_ref()
            .map_or(ReviewItemDetail::Removed, |t| {
                ReviewItemDetail::Text(short_text(t))
            }),
        ItemKind::Attachment if item.attachment_after.is_none() => ReviewItemDetail::Removed,
        ItemKind::Attachment if item.attachment_before.is_none() => ReviewItemDetail::New,
        ItemKind::Attachment => ReviewItemDetail::None,
    }
}

fn file_detail(file: &FileChange, diff: &FileDiff) -> ReviewFileDetail {
    match (diff.text, file.before.is_some()) {
        (false, true) => ReviewFileDetail::ChangedBytes(diff.after_bytes),
        (false, false) => ReviewFileDetail::NewBytes(diff.after_bytes),
        (true, false) => ReviewFileDetail::NewLines(diff.lines),
        (true, true) => ReviewFileDetail::Changed {
            added: diff.added,
            removed: diff.removed,
        },
    }
}

fn file_diff_of(file: &FileChange) -> FileDiff {
    file_diff(
        file.before.as_deref(),
        &file.after,
        FILE_DIFF_DEFAULT_CONTEXT,
    )
}

/// What the panel says about waiting files. A file id always stands for the same two versions, so
/// each is compared once.
#[derive(Debug, Default)]
pub struct ReviewFileNotes {
    details: HashMap<u64, ReviewFileDetail>,
    changed_on_disk: HashSet<u64>,
}

impl ReviewFileNotes {
    fn follow(&mut self, review: &AiReview) {
        let pending = review.pending_files();
        self.details
            .retain(|id, _| pending.iter().any(|file| file.id == *id));
        for file in pending {
            self.details
                .entry(file.id)
                .or_insert_with(|| file_detail(file, &file_diff_of(file)));
        }
    }

    fn row(&self, file: &FileChange) -> Option<ReviewFileRow> {
        Some(ReviewFileRow {
            file: file.id,
            caller: file.caller.clone(),
            path: file.shown.clone(),
            is_new: file.before.is_none(),
            detail: self.details.get(&file.id)?.clone(),
            changed_on_disk: self.changed_on_disk.contains(&file.id),
        })
    }
}

fn change_row(
    change: &ReviewChange,
    child: bool,
    document: &ReviewDocument<'_>,
) -> ReviewChangeRow {
    let items = change.items.iter().enumerate().filter_map(|(i, item)| {
        let edited_since = *document.marks.pending.get(&(change.id, i))?;
        let row = document.current.row(item.line).map(|row| row + 1);
        Some(ReviewItemRow {
            item: i,
            title: item_title(item, row),
            detail: item_detail(item),
            edited_since,
        })
    });
    ReviewChangeRow {
        change: change.id,
        caller: change.caller.clone(),
        child,
        name: change.name.clone(),
        items: items.collect(),
    }
}

pub fn review_rows(
    review: &AiReview,
    documents: &[ReviewDocument<'_>],
    target: Option<DocumentId>,
    files: &ReviewFileNotes,
) -> ReviewRows {
    let turns = review.turns();
    let known: HashSet<u64> = turns.iter().map(|turn| turn.id).collect();
    let shown_under: HashMap<u64, u64> = turns
        .iter()
        .map(|turn| {
            let nested = turn.parent != 0 && known.contains(&turn.parent);
            (turn.id, if nested { turn.parent } else { turn.id })
        })
        .collect();
    let mut changes_under: HashMap<u64, Vec<(&ReviewDocument<'_>, &ReviewChange)>> = HashMap::new();
    for document in documents {
        for change in review.changes(document.id) {
            if let Some(&turn) = shown_under.get(&change.turn) {
                changes_under
                    .entry(turn)
                    .or_default()
                    .push((document, change));
            }
        }
    }
    let mut files_under: HashMap<u64, Vec<ReviewFileRow>> = HashMap::new();
    for file in review.pending_files() {
        files_under
            .entry(file.turn)
            .or_default()
            .extend(files.row(file));
    }
    let kept_files_since = review.newest_turn_with_kept_files();

    let mut out = ReviewRows::default();
    for turn in turns.iter().rev() {
        let changes = changes_under.remove(&turn.id).unwrap_or_default();
        let files = files_under.remove(&turn.id).unwrap_or_default();
        let restorable = !files.is_empty()
            || kept_files_since.is_some_and(|newest| newest >= turn.id)
            || changes
                .iter()
                .any(|(_, change)| change.items.iter().any(|item| !item.undone));
        let mut here = Vec::new();
        for (document, change) in changes {
            if target == Some(document.id) {
                here.push(change_row(change, change.turn != turn.id, document));
            } else {
                add_elsewhere(&mut out.elsewhere, document, change);
            }
        }
        if !here.is_empty() || !files.is_empty() {
            out.turns.push(ReviewTurnRow {
                turn: turn.id,
                number: turn.number,
                label: turn.label.clone(),
                restorable,
                changes: here,
                files,
            });
        }
    }
    out
}

fn add_elsewhere(
    rows: &mut Vec<ReviewElsewhereRow>,
    document: &ReviewDocument<'_>,
    change: &ReviewChange,
) {
    let pending = &document.marks.pending;
    let waiting = (0..change.items.len())
        .filter(|item| pending.contains_key(&(change.id, *item)))
        .count();
    if waiting == 0 {
        return;
    }
    if let Some(row) = rows.iter_mut().find(|row| row.document == document.id) {
        row.waiting += waiting;
    } else {
        rows.push(ReviewElsewhereRow {
            document: document.id,
            title: document.title.clone(),
            waiting,
        });
    }
}

pub fn current_change(
    review: &AiReview,
    marks: &DocumentMarks,
    session: &DocumentSession,
) -> Option<ReviewCurrent> {
    let current = session.document();
    let line = session.selection().active?;
    let mark = marks.marks.get(&line)?;
    let row = current.row(line);
    let index = marks
        .in_row_order
        .partition_point(|other| current.row(*other) < row);
    let change = review.change(mark.newest)?;
    let (oldest, item) = mark.oldest;
    let before = review.change(oldest)?.items[item].before.as_ref();
    let text = |text: &[u8]| String::from_utf8_lossy(text).into_owned();
    Some(ReviewCurrent {
        caller: change.caller.clone(),
        name: change.name.clone(),
        index: index + 1,
        count: marks.in_row_order.len(),
        edited_since: mark.edited_since,
        inserted: before.is_none(),
        before: before.map(|line| text(&line.text)).unwrap_or_default(),
        now: current
            .line(line)
            .map(|line| text(&line.text))
            .unwrap_or_default(),
    })
}

/// The waiting line to select after a step from the active line, wrapping at either end.
pub fn step_target(
    marks: &DocumentMarks,
    session: &DocumentSession,
    direction: i32,
) -> Option<LineId> {
    let current = session.document();
    let lines = &marks.in_row_order;
    let from = session
        .selection()
        .active
        .and_then(|line| current.row(line));
    if direction >= 0 {
        let next = lines.partition_point(|line| current.row(*line) <= from);
        lines.get(next).or_else(|| lines.first()).copied()
    } else {
        let before = lines.partition_point(|line| current.row(*line) < from);
        let previous = before.checked_sub(1).and_then(|at| lines.get(at));
        previous.or_else(|| lines.last()).copied()
    }
}

pub fn first_line_of(
    review: &AiReview,
    change: u64,
    item: Option<usize>,
    current: &SubtitleDocument,
) -> Option<LineId> {
    let picked = review.change(change)?;
    picked
        .items
        .iter()
        .enumerate()
        .find(|(i, it)| {
            item.is_none_or(|want| want == *i)
                && it.kind == ItemKind::Line
                && current.row(it.line).is_some()
        })
        .map(|(_, it)| it.line)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDiffLineKind {
    Same,
    Removed,
    Added,
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFileDiff {
    pub text: bool,
    pub lines: Vec<(FileDiffLineKind, String)>,
}

pub fn review_file_diff(review: &AiReview, file: u64) -> Option<ReviewFileDiff> {
    let change = review.file(file)?;
    let diff = file_diff_of(change);
    Some(ReviewFileDiff {
        text: diff.text,
        lines: diff
            .shown
            .into_iter()
            .map(|l| {
                let kind = match l.kind {
                    FileDiffKind::Same => FileDiffLineKind::Same,
                    FileDiffKind::Removed => FileDiffLineKind::Removed,
                    FileDiffKind::Added => FileDiffLineKind::Added,
                    FileDiffKind::Gap => FileDiffLineKind::Gap,
                };
                (kind, l.text)
            })
            .collect(),
    })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct FsReviewDisk;

impl ReviewDisk for FsReviewDisk {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        atomic_write(Path::new(path), bytes, None).is_ok()
    }

    fn remove(&mut self, path: &str) -> bool {
        let p = Path::new(path);
        !p.exists() || std::fs::remove_file(p).is_ok()
    }
}

fn changed_on_disk(
    file: u64,
    controller: &ReviewController,
    disk: &Mutex<dyn ReviewDisk + Send>,
) -> bool {
    let path = controller.with_review(|r| r.file(file).map(|file| file.path.clone()));
    let Some(path) = path else {
        return false;
    };
    let now = disk.lock().unwrap_or_else(|e| e.into_inner()).read(&path);
    controller.with_review(|r| r.file(file).is_some_and(|file| file.before != now))
}

struct ReadSessions<'a>(Vec<(DocumentId, &'a DocumentSession)>);

impl ReviewSessions for ReadSessions<'_> {
    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.0.iter().find(|(d, _)| *d == id).map(|(_, s)| *s)
    }

    fn session_mut(&mut self, _id: DocumentId) -> Option<&mut DocumentSession> {
        None
    }
}

struct OneSession<'a>(DocumentId, &'a mut DocumentSession);

impl ReviewSessions for OneSession<'_> {
    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        (id == self.0).then_some(&*self.1)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        (id == self.0).then_some(&mut *self.1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptFile {
    Kept,
    ChangedOnDisk,
    WriteFailed,
}

/// The waiting changes, the target tab or a tab's title changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewHubChanged;

/// The active Line, or what the AI's change to it looks like now, changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewCurrentChanged;

/// The Lines of an open document changed while AI is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewedDocumentEdited(pub DocumentId);

/// A command asks the strip or the panel to show its edited-since question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewHubAsk {
    Line,
    All(usize),
}

/// App-wide AI review state shared by the Review panel, the line-editor strip, tab badges and the
/// review commands.
pub struct AiReviewHub {
    controller: Arc<ReviewController>,
    features: AiFeatures,
    disk: Arc<Mutex<dyn ReviewDisk + Send>>,
    marks: HashMap<DocumentId, DocumentMarks>,
    files: ReviewFileNotes,
    disk_check: Option<Task<()>>,
    session_subs: HashMap<DocumentId, Subscription>,
    pending_ask: Option<ReviewHubAsk>,
    _review_subs: Vec<ReviewSubscription>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ReviewHubChanged> for AiReviewHub {}
impl EventEmitter<ReviewCurrentChanged> for AiReviewHub {}
impl EventEmitter<ReviewedDocumentEdited> for AiReviewHub {}
impl EventEmitter<ReviewHubAsk> for AiReviewHub {}

pub struct AiReviewHandle(pub Entity<AiReviewHub>);

impl Global for AiReviewHandle {}

impl AiReviewHub {
    pub fn install(
        controller: Arc<ReviewController>,
        features: AiFeatures,
        cx: &mut App,
    ) -> Entity<AiReviewHub> {
        let hub = cx.new(|cx| Self::new(controller, features, cx));
        cx.set_global(AiReviewHandle(hub.clone()));
        let lines = cx.new(|_| LinesToReview::default());
        cx.set_global(LinesToReviewHandle(lines));
        let steps = cx.new(|_| AiSteps::default());
        cx.set_global(AiStepsHandle(steps));
        hub
    }

    pub fn global(cx: &App) -> Option<Entity<AiReviewHub>> {
        cx.try_global::<AiReviewHandle>().map(|h| h.0.clone())
    }

    fn new(
        controller: Arc<ReviewController>,
        features: AiFeatures,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, rx) = futures::channel::mpsc::unbounded::<()>();
        let on_review = {
            let tx = tx.clone();
            controller.subscribe_review_changed(move || {
                let _ = tx.unbounded_send(());
            })
        };
        let on_current = {
            let tx = tx.clone();
            controller.subscribe_current_changed(move || {
                let _ = tx.unbounded_send(());
            })
        };
        {
            let tx = tx.clone();
            features.on_switched(Arc::new(move |_| {
                let _ = tx.unbounded_send(());
            }));
        }
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            let mut rx = rx;
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                if this.update(cx, |hub, cx| hub.reread(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut subs = Vec::new();
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&workspace, |hub, ws, _: &WorkspaceChanged, cx| {
                    hub.watch_sessions(&ws, cx);
                    hub.changed(cx);
                }),
            );
            subs.push(
                cx.subscribe(&workspace, |hub, _, _: &ActiveDocumentChanged, cx| {
                    hub.changed(cx);
                }),
            );
        }
        let mut hub = Self {
            controller,
            features,
            disk: Arc::new(Mutex::new(FsReviewDisk)),
            marks: HashMap::new(),
            files: ReviewFileNotes::default(),
            disk_check: None,
            session_subs: HashMap::new(),
            pending_ask: None,
            _review_subs: vec![on_review, on_current],
            _subs: subs,
        };
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            hub.watch_sessions(&workspace, cx);
        }
        hub.reread(cx);
        hub
    }

    pub fn ask_line_confirm(&mut self, cx: &mut Context<Self>) {
        cx.emit(ReviewHubAsk::Line);
    }

    pub fn ask_all_confirm(&mut self, edited: usize, cx: &mut Context<Self>) {
        self.pending_ask = Some(ReviewHubAsk::All(edited));
        cx.emit(ReviewHubAsk::All(edited));
    }

    pub fn take_pending_ask(&mut self) -> Option<ReviewHubAsk> {
        self.pending_ask.take()
    }

    pub fn set_disk(&mut self, disk: Arc<Mutex<dyn ReviewDisk + Send>>) {
        self.disk = disk;
    }

    pub fn controller(&self) -> &Arc<ReviewController> {
        &self.controller
    }

    pub fn on(&self) -> bool {
        self.features.on()
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.publish_lines(cx);
        self.publish_steps(cx);
        cx.emit(ReviewHubChanged);
        cx.notify();
    }

    fn publish_lines(&self, cx: &mut Context<Self>) {
        let Some(shown) = cx.try_global::<LinesToReviewHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let lines = self.controller.with_review(|review| {
            let of_document =
                |(id, marks): (&DocumentId, &DocumentMarks)| (*id, marks.waiting_lines(review));
            self.marks.iter().map(of_document).collect()
        });
        shown.update(cx, |shown, cx| {
            if shown.replace(lines) {
                cx.notify();
            }
        });
    }

    fn publish_steps(&self, cx: &mut Context<Self>) {
        let Some(shown) = cx.try_global::<AiStepsHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let steps = self.controller.with_review(|review| {
            let reviewed = review.documents().into_iter().filter(|_| self.on());
            reviewed.map(|id| (id, review.ai_steps(id))).collect()
        });
        shown.update(cx, |shown, cx| {
            if shown.replace(steps) {
                cx.notify();
            }
        });
    }

    fn reread(&mut self, cx: &mut Context<Self>) {
        self.marks.clear();
        if self.on() {
            for document in self.controller.with_review(|r| r.documents()) {
                self.read_marks(document, cx);
            }
            self.controller.with_review(|r| self.files.follow(r));
        }
        self.check_files(cx);
        self.changed(cx);
    }

    fn read_marks(&mut self, document: DocumentId, cx: &App) {
        let marks = Self::workspace(cx).and_then(|workspace| {
            let session = workspace.read(cx).session(document, cx)?;
            Some(
                self.controller
                    .with_review(|r| DocumentMarks::of(r, document, session)),
            )
        });
        self.marks.extend(marks.map(|marks| (document, marks)));
    }

    fn session_changed(&mut self, document: DocumentId, diff: SessionDiff, cx: &mut Context<Self>) {
        if !(diff.document || diff.selection) || !self.on() {
            return;
        }
        if diff.document {
            cx.emit(ReviewedDocumentEdited(document));
            if self.marks.contains_key(&document) {
                self.read_marks(document, cx);
                self.changed(cx);
            }
        }
        let has_marks = |marks: &DocumentMarks| !marks.marks.is_empty();
        if self.marks.get(&document).is_some_and(has_marks) && Self::target(cx) == Some(document) {
            cx.emit(ReviewCurrentChanged);
        }
    }

    /// Looks again at which waiting files changed on disk after the AI read them.
    pub fn check_files(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<u64> = if self.on() {
            self.controller
                .with_review(|r| r.pending_files().iter().map(|file| file.id).collect())
        } else {
            Vec::new()
        };
        if waiting.is_empty() {
            self.disk_check = None;
            self.files.changed_on_disk.clear();
            return;
        }
        let controller = Arc::clone(&self.controller);
        let disk = Arc::clone(&self.disk);
        let changed = cx.background_spawn(async move {
            let is_changed = |id: &u64| changed_on_disk(*id, &controller, &disk);
            waiting
                .into_iter()
                .filter(is_changed)
                .collect::<HashSet<u64>>()
        });
        self.disk_check = Some(cx.spawn(async move |hub, cx| {
            let changed = changed.await;
            let _ = hub.update(cx, |hub, cx| {
                if hub.files.changed_on_disk != changed {
                    hub.files.changed_on_disk = changed;
                    hub.changed(cx);
                }
            });
        }));
    }

    fn watch_sessions(&mut self, workspace: &Entity<WorkspaceEntity>, cx: &mut Context<Self>) {
        let open: Vec<DocumentId> = workspace.read(cx).open_documents().to_vec();
        self.session_subs.retain(|id, _| open.contains(id));
        let closed: Vec<DocumentId> = self
            .controller
            .with_review(|r| r.documents())
            .into_iter()
            .filter(|d| !open.contains(d))
            .collect();
        for document in closed {
            self.controller.with_review_mut(|r| r.forget(document));
            self.marks.remove(&document);
        }
        for id in open {
            if self.session_subs.contains_key(&id) {
                continue;
            }
            if let Some(session) = workspace.read(cx).session_entity(id) {
                let sub = cx.subscribe(
                    &session,
                    move |hub, _, event: &DocumentSessionChanged, cx| {
                        hub.session_changed(id, event.diff, cx);
                    },
                );
                self.session_subs.insert(id, sub);
            }
        }
    }

    fn workspace(cx: &App) -> Option<Entity<WorkspaceEntity>> {
        cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
    }

    pub fn target(cx: &App) -> Option<DocumentId> {
        Self::workspace(cx)?.read(cx).active_document()
    }

    fn session_entity(document: DocumentId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        Self::workspace(cx)?.read(cx).session_entity(document)
    }

    pub fn target_title(cx: &App) -> String {
        let Some(workspace) = Self::workspace(cx) else {
            return String::new();
        };
        let ws = workspace.read(cx);
        ws.active_document()
            .map(|id| document_title(ws, id, cx))
            .unwrap_or_default()
    }

    pub fn rows(&self, cx: &App) -> ReviewRows {
        if !self.on() {
            return ReviewRows::default();
        }
        let Some(workspace) = Self::workspace(cx) else {
            return ReviewRows::default();
        };
        let ws = workspace.read(cx);
        let documents: Vec<ReviewDocument<'_>> = ws
            .open_documents()
            .iter()
            .filter_map(|&id| {
                Some(ReviewDocument {
                    id,
                    marks: self.marks.get(&id)?,
                    title: document_title(ws, id, cx),
                    current: ws.session(id, cx)?.document(),
                })
            })
            .collect();
        self.controller.with_review(|review| {
            review_rows(review, &documents, ws.active_document(), &self.files)
        })
    }

    pub fn waiting_in(&self, document: DocumentId) -> usize {
        self.marks_of(document).map_or(0, DocumentMarks::waiting)
    }

    /// Sub-agent callers with their waiting counts, sorted, for a tab badge's hover text.
    pub fn waiting_by_child(&self, document: DocumentId) -> Vec<(String, usize)> {
        self.marks_of(document)
            .map(|marks| marks.by_child.clone())
            .unwrap_or_default()
    }

    fn marks_of(&self, document: DocumentId) -> Option<&DocumentMarks> {
        self.marks.get(&document).filter(|_| self.on())
    }

    pub fn pending_file_count(&self) -> usize {
        if !self.on() {
            return 0;
        }
        self.controller.with_review(|r| r.pending_files().len())
    }

    pub fn waiting_files(&self) -> Vec<String> {
        if !self.on() {
            return Vec::new();
        }
        self.controller.with_review(|r| {
            r.pending_files()
                .into_iter()
                .map(|file| file.shown.clone())
                .collect()
        })
    }

    /// Whether every waiting file was written; the others stay in the review.
    pub fn keep_all_files(&mut self, cx: &mut Context<Self>) -> bool {
        let stayed = {
            let mut disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
            self.controller
                .with_review_mut(|r| r.keep_all_files(&mut DiskMut(&mut *disk), false))
        };
        self.reread(cx);
        stayed.is_empty()
    }

    pub fn discard_all_files(&mut self, cx: &mut Context<Self>) {
        self.controller.with_review_mut(|r| r.undo_all_files());
        self.reread(cx);
    }

    /// Waiting items in the target tab plus every staged file, as the panel header and status bar count them.
    pub fn waiting(&self, cx: &App) -> usize {
        Self::target(cx).map_or(0, |d| self.waiting_in(d)) + self.pending_file_count()
    }

    pub fn current(&self, cx: &App) -> Option<ReviewCurrent> {
        let document = Self::target(cx)?;
        let marks = self.marks_of(document)?;
        let session = Self::workspace(cx)?.read(cx).session(document, cx)?;
        self.controller
            .with_review(|r| current_change(r, marks, session))
    }

    fn picked_document(&self, change: Option<u64>, cx: &App) -> Option<DocumentId> {
        match change {
            Some(id) => self
                .controller
                .with_review(|r| r.change(id).map(|c| c.document)),
            None => Self::target(cx),
        }
    }

    pub fn edited_since(&self, change: Option<u64>, item: Option<usize>, cx: &App) -> usize {
        let Some(document) = self.picked_document(change, cx) else {
            return 0;
        };
        let Some(session) = Self::workspace(cx).and_then(|w| w.read(cx).session(document, cx))
        else {
            return 0;
        };
        self.controller.with_review(|r| {
            r.edited_since(
                document,
                session,
                ReviewTarget {
                    change,
                    item,
                    line: None,
                },
            )
            .len()
        })
    }

    pub fn keep(
        &mut self,
        change: Option<u64>,
        item: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(document) = self.picked_document(change, cx)
            && let Some(workspace) = Self::workspace(cx)
            && let Some(session) = workspace.read(cx).session(document, cx)
        {
            self.controller.with_review_mut(|r| {
                r.keep(
                    document,
                    session,
                    ReviewTarget {
                        change,
                        item,
                        line: None,
                    },
                );
            });
        }
        if change.is_none() && item.is_none() {
            return self.keep_all_files(cx);
        }
        self.reread(cx);
        true
    }

    /// Keeps only the single review change `change_id`, optionally verifying it belongs to `expected_document`.
    pub fn keep_change(
        &mut self,
        change_id: u64,
        expected_document: Option<DocumentId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(document) = self
            .controller
            .with_review(|r| r.change(change_id).map(|c| c.document))
        else {
            return false;
        };
        if expected_document.is_some_and(|expected| expected != document) {
            return false;
        }
        let Some(workspace) = Self::workspace(cx) else {
            return false;
        };
        let Some(session) = workspace.read(cx).session(document, cx) else {
            return false;
        };
        let target = ReviewTarget {
            change: Some(change_id),
            item: None,
            line: None,
        };
        let had_waiting = self.controller.with_review(|r| {
            r.pending(document, session)
                .into_iter()
                .any(|p| p.change == change_id)
        });
        if !had_waiting {
            return false;
        }
        self.controller
            .with_review_mut(|r| r.keep(document, session, target));
        self.reread(cx);
        true
    }

    /// Undoes only the single review change `change_id`, optionally verifying it belongs to `expected_document`.
    pub fn undo_change(
        &mut self,
        change_id: u64,
        expected_document: Option<DocumentId>,
        force: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(document) = self
            .controller
            .with_review(|r| r.change(change_id).map(|c| c.document))
        else {
            return false;
        };
        if expected_document.is_some_and(|expected| expected != document) {
            return false;
        }
        let target = ReviewTarget {
            change: Some(change_id),
            item: None,
            line: None,
        };
        self.undo_in(document, target, force, cx)
    }

    fn undo_in(
        &mut self,
        document: DocumentId,
        target: ReviewTarget,
        force: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = Self::session_entity(document, cx) else {
            return false;
        };
        let controller = Arc::clone(&self.controller);
        let undone = session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| {
                controller.with_review_mut(|r| r.undo(document, s, target, force))
            })
        });
        self.reread(cx);
        matches!(undone, Ok(true))
    }

    pub fn undo(
        &mut self,
        change: Option<u64>,
        item: Option<usize>,
        force: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let document = self.picked_document(change, cx);
        let files = change.is_none()
            && item.is_none()
            && self
                .controller
                .with_review(|r| !r.pending_files().is_empty());
        if files {
            self.controller.with_review_mut(|r| r.undo_all_files());
        }
        let target = ReviewTarget {
            change,
            item,
            line: None,
        };
        let undone = document.is_some_and(|d| self.undo_in(d, target, force, cx));
        if files {
            self.reread(cx);
        }
        undone || files
    }

    pub fn line_edited_since(&self, cx: &App) -> usize {
        let Some(document) = Self::target(cx) else {
            return 0;
        };
        let Some(session) = Self::workspace(cx).and_then(|w| w.read(cx).session(document, cx))
        else {
            return 0;
        };
        let Some(line) = session.selection().active else {
            return 0;
        };
        self.controller.with_review(|r| {
            r.edited_since(
                document,
                session,
                ReviewTarget {
                    line: Some(line),
                    ..ReviewTarget::default()
                },
            )
            .len()
        })
    }

    pub fn keep_line(&mut self, cx: &mut Context<Self>) {
        let Some(document) = Self::target(cx) else {
            return;
        };
        let Some(workspace) = Self::workspace(cx) else {
            return;
        };
        if let Some(session) = workspace.read(cx).session(document, cx)
            && let Some(line) = session.selection().active
        {
            self.controller.with_review_mut(|r| {
                r.keep(
                    document,
                    session,
                    ReviewTarget {
                        line: Some(line),
                        ..ReviewTarget::default()
                    },
                );
            });
        }
        self.reread(cx);
    }

    pub fn undo_line(&mut self, force: bool, cx: &mut Context<Self>) -> bool {
        let Some(document) = Self::target(cx) else {
            return false;
        };
        let line = Self::workspace(cx).and_then(|w| {
            w.read(cx)
                .session(document, cx)
                .and_then(|s| s.selection().active)
        });
        let Some(line) = line else {
            return false;
        };
        let target = ReviewTarget {
            line: Some(line),
            ..ReviewTarget::default()
        };
        self.undo_in(document, target, force, cx)
    }

    fn select_in_target(line: LineId, cx: &mut App) -> bool {
        let Some(document) = Self::target(cx) else {
            return false;
        };
        let Some(session) = Self::session_entity(document, cx) else {
            return false;
        };
        session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx))
    }

    pub fn step(&mut self, direction: i32, cx: &mut Context<Self>) -> bool {
        let Some(document) = Self::target(cx) else {
            return false;
        };
        let next = Self::workspace(cx).and_then(|w| {
            let session = w.read(cx).session(document, cx)?;
            step_target(self.marks_of(document)?, session, direction)
        });
        next.is_some_and(|line| Self::select_in_target(line, cx))
    }

    pub fn show(&mut self, change: u64, item: Option<usize>, cx: &mut Context<Self>) {
        let Some(document) = Self::target(cx) else {
            return;
        };
        if self.picked_document(Some(change), cx) != Some(document) {
            return;
        }
        let line = Self::workspace(cx).and_then(|w| {
            let session = w.read(cx).session(document, cx)?;
            self.controller
                .with_review(|r| first_line_of(r, change, item, session.document()))
        });
        if let Some(line) = line {
            Self::select_in_target(line, cx);
        }
    }

    pub fn go_to_tab(&mut self, document: DocumentId, cx: &mut Context<Self>) {
        if let Some(workspace) = Self::workspace(cx) {
            workspace.update(cx, |ws, cx| ws.set_active(document, cx));
        }
    }

    pub fn keep_file(&mut self, file: u64, force: bool, cx: &mut Context<Self>) -> KeptFile {
        let result = {
            let mut disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
            self.controller
                .with_review_mut(|r| r.keep_file(file, &mut DiskMut(&mut *disk), force))
        };
        self.reread(cx);
        match result {
            KeepFileResult::Kept => KeptFile::Kept,
            KeepFileResult::ChangedOnDisk => KeptFile::ChangedOnDisk,
            KeepFileResult::WriteFailed | KeepFileResult::NotWaiting => KeptFile::WriteFailed,
        }
    }

    pub fn undo_file(&mut self, file: u64, cx: &mut Context<Self>) {
        self.controller.with_review_mut(|r| r.undo_file(file));
        self.reread(cx);
    }

    pub fn file_diff(&self, file: u64) -> Option<ReviewFileDiff> {
        self.controller.with_review(|r| review_file_diff(r, file))
    }

    pub fn checkpoint(&self, turn: u64, cx: &App) -> ReviewCheckpoint {
        let Some(workspace) = Self::workspace(cx) else {
            return ReviewCheckpoint::default();
        };
        let ws = workspace.read(cx);
        let sessions = ReadSessions(
            ws.open_documents()
                .iter()
                .filter_map(|&id| Some((id, ws.session(id, cx)?)))
                .collect(),
        );
        let disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        self.controller.with_review(|r| {
            let files = r.checkpoint_files(turn, &DiskRef(&*disk));
            ReviewCheckpoint {
                documents: r
                    .checkpoint(turn, &sessions)
                    .into_iter()
                    .map(|d| ReviewCheckpointRow {
                        title: document_title(ws, d.document, cx),
                        lines: d.lines,
                        others: d.others,
                        edited_since: d.edited_since.len(),
                    })
                    .collect(),
                files: files.staged + files.kept,
                files_changed_since: files.changed_since.len(),
            }
        })
    }

    pub fn restore(
        &mut self,
        turn: u64,
        force: bool,
        force_files: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let files = {
            let mut disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
            let files = self
                .controller
                .with_review(|r| r.checkpoint_files(turn, &DiskRef(&*disk)));
            if files.staged + files.kept > 0 {
                self.controller.with_review_mut(|r| {
                    r.restore_files(turn, &mut DiskMut(&mut *disk), force_files)
                });
            }
            files.staged + files.kept
        };
        let documents: Vec<DocumentId> = self.controller.with_review(|r| {
            let mut out = Vec::new();
            for document in r.documents() {
                if r.changes(document).iter().any(|c| c.turn >= turn) {
                    out.push(document);
                }
            }
            out
        });
        let mut restored = 0;
        for document in documents {
            let Some(session) = Self::session_entity(document, cx) else {
                continue;
            };
            let controller = Arc::clone(&self.controller);
            let done = session.update(cx, |entity, cx| {
                entity.update_session(cx, |s| {
                    controller
                        .with_review_mut(|r| r.restore(turn, &mut OneSession(document, s), force))
                })
            });
            restored += done.unwrap_or(0);
        }
        self.reread(cx);
        restored > 0 || files > 0
    }
}

struct DiskRef<'a>(&'a (dyn ReviewDisk + Send));

impl ReviewDisk for DiskRef<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.read(path)
    }

    fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
        false
    }

    fn remove(&mut self, _path: &str) -> bool {
        false
    }
}

struct DiskMut<'a>(&'a mut (dyn ReviewDisk + Send));

impl ReviewDisk for DiskMut<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.read(path)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        self.0.write(path, bytes)
    }

    fn remove(&mut self, path: &str) -> bool {
        self.0.remove(path)
    }
}

fn document_title(ws: &WorkspaceEntity, id: DocumentId, cx: &App) -> String {
    ws.destination(id)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| crate::tr_cx(cx, "documents-untitled").to_string())
}

/// Human data size as Qt's `QLocale::formattedDataSize` (IEC units, two decimals).
pub fn formatted_data_size(bytes: usize) -> String {
    const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ai::features::AiFeaturePorts;
    use hikari_ass::load_ass;
    use hikari_document::{Command, SharedLine};
    use std::collections::BTreeSet;

    const SCRIPT: &[u8] = b"[Script Info]\nTitle: t\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\nDialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";

    fn ids(session: &DocumentSession) -> Vec<LineId> {
        session.document().lines().map(|l| l.id).collect()
    }

    fn set_texts(session: &mut DocumentSession, edits: &[(LineId, &str)]) {
        let edits: Vec<(LineId, String)> =
            edits.iter().map(|(i, t)| (*i, (*t).to_owned())).collect();
        let command = Command::new(
            b"edit".to_vec(),
            session.revision(),
            BTreeSet::new(),
            false,
            |doc: &mut SubtitleDocument| {
                for (id, text) in &edits {
                    let mut line = (**doc.line(*id).expect("line")).clone();
                    line.text = text.clone().into_bytes();
                    doc.replace_line(SharedLine::new(line));
                }
                true
            },
        );
        session.run(command).expect("edit runs");
    }

    fn ai_edit(
        review: &mut AiReview,
        doc: DocumentId,
        session: &mut DocumentSession,
        edits: &[(LineId, &str)],
    ) {
        let before = session.document().clone();
        let previous = session.content_id();
        set_texts(session, edits);
        review.record(
            doc,
            "ai:inline",
            "AI",
            "Rewrite (2 lines)",
            &before,
            previous,
            session,
        );
    }

    #[test]
    fn turns_waiting_and_stepping_follow_the_target_tab() {
        let here = DocumentId(1);
        let there = DocumentId(2);
        let mut a = DocumentSession::from_loaded(load_ass(SCRIPT));
        let mut b = DocumentSession::from_loaded(load_ass(SCRIPT));
        let la = ids(&a);
        let lb = ids(&b);
        let mut review = AiReview::new();
        review.begin_turn("ai:inline", "Rewrite · less formal", 0);
        ai_edit(
            &mut review,
            here,
            &mut a,
            &[(la[0], "ONE"), (la[2], "THREE")],
        );
        ai_edit(&mut review, there, &mut b, &[(lb[1], "TWO")]);

        let marks_here = DocumentMarks::of(&review, here, &a);
        let marks_there = DocumentMarks::of(&review, there, &b);
        let docs = [
            ReviewDocument {
                id: here,
                title: "a.ass".into(),
                current: a.document(),
                marks: &marks_here,
            },
            ReviewDocument {
                id: there,
                title: "b.ass".into(),
                current: b.document(),
                marks: &marks_there,
            },
        ];
        let rows = review_rows(&review, &docs, Some(here), &ReviewFileNotes::default());
        let mine = rows.turns;
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].label, "Rewrite · less formal");
        let titles: Vec<_> = mine[0].changes[0]
            .items
            .iter()
            .map(|i| i.title.clone())
            .collect();
        assert_eq!(
            titles,
            vec![ReviewItemTitle::LineAt(1), ReviewItemTitle::LineAt(3)]
        );
        assert_eq!(
            rows.elsewhere,
            vec![ReviewElsewhereRow {
                document: there,
                title: "b.ass".into(),
                waiting: 1
            }]
        );
        assert_eq!(marks_here.waiting(), 2);

        a.set_selection(Selection::single(la[2]));
        assert_eq!(step_target(&marks_here, &a, 1), Some(la[0]));
        a.set_selection(Selection::single(la[0]));
        assert_eq!(step_target(&marks_here, &a, -1), Some(la[2]));

        set_texts(&mut a, &[(la[0], "mine now")]);
        let marks = DocumentMarks::of(&review, here, &a);
        let current = current_change(&review, &marks, &a).expect("line 1 still waits");
        assert!(current.edited_since);
        assert_eq!((current.index, current.count), (1, 2));
        assert_eq!(current.before, "one");
    }

    #[test]
    fn keeping_a_new_file_makes_its_folder() {
        let folder = std::env::temp_dir().join(format!("hikari-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("notes").join("glossary.txt");
        let shown = path.to_string_lossy().into_owned();
        let mut review = AiReview::new();
        let file = review.stage_file("ai:1", "AI", shown.clone(), shown, None, "a = b");
        assert_eq!(
            review.keep_file(file, &mut FsReviewDisk, false),
            KeepFileResult::Kept
        );
        assert_eq!(std::fs::read(&path).expect("the kept file"), b"a = b");
        std::fs::remove_dir_all(&folder).expect("clean up");
    }

    #[gpui::test]
    fn moving_the_selection_leaves_the_waiting_changes_alone(cx: &mut gpui::TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let document = workspace.update(cx, |ws, cx| {
            ws.create_unsaved(SubtitleDocument::new(load_ass(SCRIPT).document), cx)
        });
        let session = workspace.read_with(cx, |ws, _| ws.session_entity(document));
        let session = session.expect("session");
        let lines = session.read_with(cx, |s, _| ids(s.session()));
        let review = Arc::new(ReviewController::new());
        session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| {
                let edits = [(lines[0], "ONE"), (lines[2], "THREE")];
                review.with_review_mut(|r| ai_edit(r, document, s, &edits));
            });
        });
        let hub = cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let settings = crate::settings_bridge::new_ai_settings_store(
                &hikari_shell::SettingsEntity::in_memory(hikari_settings::Defaults::default()),
            );
            let switched_on = settings
                .lock()
                .expect("settings")
                .set(hikari_settings::ids::AI_OFF, false);
            switched_on.expect("switch AI on");
            let features = AiFeatures::new(settings, AiFeaturePorts::default());
            AiReviewHub::install(review, features, cx)
        });
        let heard = Arc::new(Mutex::new((0, 0)));
        let (changed, current) = (Arc::clone(&heard), Arc::clone(&heard));
        cx.update(|cx| {
            cx.subscribe(&hub, move |_, _: &ReviewHubChanged, _| {
                changed.lock().expect("heard").0 += 1;
            })
            .detach();
            cx.subscribe(&hub, move |_, _: &ReviewCurrentChanged, _| {
                current.lock().expect("heard").1 += 1;
            })
            .detach();
        });

        session.update(cx, |s, cx| s.set_selection(Selection::single(lines[2]), cx));
        cx.run_until_parked();
        assert_eq!(*heard.lock().expect("heard"), (0, 1));
        let shown = hub.read_with(cx, |hub, cx| hub.current(cx));
        assert_eq!(shown.map(|c| (c.index, c.count)), Some((2, 2)));

        session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| set_texts(s, &[(lines[2], "mine")]));
        });
        cx.run_until_parked();
        assert_eq!(*heard.lock().expect("heard"), (1, 2));
        let shown = hub.read_with(cx, |hub, cx| hub.current(cx));
        assert!(shown.is_some_and(|c| c.edited_since));
    }

    #[gpui::test]
    fn keep_all_writes_files_without_an_open_document_and_reports_the_unwritten(
        cx: &mut gpui::TestAppContext,
    ) {
        let folder = std::env::temp_dir().join(format!("hikari-keep-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("taken"), b"a file").expect("file in the way");
        let path = |name: &str| folder.join(name).to_string_lossy().into_owned();
        let (writable, blocked) = (path("notes.txt"), path("taken/notes.txt"));
        let review = Arc::new(ReviewController::new());
        let hub = cx.update(|cx| {
            let settings = crate::settings_bridge::new_ai_settings_store(
                &hikari_shell::SettingsEntity::in_memory(hikari_settings::Defaults::default()),
            );
            let switched_on = settings
                .lock()
                .expect("settings")
                .set(hikari_settings::ids::AI_OFF, false);
            switched_on.expect("switch AI on");
            let features = AiFeatures::new(settings, AiFeaturePorts::default());
            AiReviewHub::install(Arc::clone(&review), features, cx)
        });
        let stage = |path: &str| {
            review.with_review_mut(|r| r.stage_file("ai:1", "AI", path, path, None, "a = b"));
        };

        stage(&writable);
        assert!(hub.update(cx, |hub, cx| hub.keep(None, None, cx)));
        assert_eq!(std::fs::read(&writable).expect("the kept file"), b"a = b");

        stage(&blocked);
        assert!(!hub.update(cx, |hub, cx| hub.keep(None, None, cx)));
        assert_eq!(hub.read_with(cx, |hub, _| hub.waiting_files()), [blocked]);
        std::fs::remove_dir_all(&folder).expect("clean up");
    }
}
