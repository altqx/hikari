use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription};
use hikari_ai::ai_review::{
    AiReview, FileChange, ItemKind, KeepFileResult, ReviewDisk, ReviewItem, ReviewSessions,
    ReviewTarget,
};
use hikari_ai::features::AiFeatures;
use hikari_ai::file_diff::{FILE_DIFF_DEFAULT_CONTEXT, FileDiff, FileDiffKind, file_diff};
use hikari_ai::review_controller::{ReviewController, ReviewSubscription};
use hikari_document::{DocumentId, DocumentSession, Line, LineId, Selection, SubtitleDocument};
use hikari_shell::{
    ActiveDocumentChanged, DocumentSessionEntity, LinesToReview, LinesToReviewHandle, WaitingLine,
    WorkspaceChanged, WorkspaceEntity, WorkspaceHandle,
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
    pub document: DocumentId,
    pub title: String,
    pub target: bool,
    pub waiting: usize,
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
    pub session: &'a DocumentSession,
}

#[derive(Debug, Clone)]
struct Mark {
    before: Option<Line>,
    edited_since: bool,
    newest: u64,
}

#[derive(Debug, Default)]
struct DocumentMarks {
    marks: BTreeMap<LineId, Mark>,
    off_grid_changes: Vec<u64>,
    pending: HashMap<(u64, usize), bool>,
}

impl DocumentMarks {
    fn of(review: &AiReview, document: DocumentId, current: &SubtitleDocument) -> Self {
        let mut out = Self::default();
        for p in review.pending(document, current) {
            out.pending.insert((p.change, p.item), p.edited_since);
            let Some(change) = review.change(p.change) else {
                continue;
            };
            let item = &change.items[p.item];
            if item.kind != ItemKind::Line || item.after.is_none() {
                out.off_grid_changes.push(p.change);
                continue;
            }
            let mark = out.marks.entry(item.line).or_insert_with(|| Mark {
                before: item.before.clone(),
                edited_since: false,
                newest: p.change,
            });
            mark.edited_since |= p.edited_since;
            mark.newest = p.change;
        }
        out
    }

    fn waiting(&self) -> usize {
        self.marks.len() + self.off_grid_changes.len()
    }

    fn into_waiting_lines(self) -> HashMap<LineId, WaitingLine> {
        self.marks
            .into_iter()
            .map(|(line, mark)| {
                let waiting = WaitingLine {
                    before: mark.before,
                    edited_since: mark.edited_since,
                };
                (line, waiting)
            })
            .collect()
    }

    fn lines_in_row_order(&self, current: &SubtitleDocument) -> Vec<LineId> {
        current
            .lines()
            .map(|l| l.id)
            .filter(|id| self.marks.contains_key(id))
            .collect()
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

/// The Review panel's turns, newest first, with the target document's changes marked `target`.
pub fn review_turns(
    review: &AiReview,
    documents: &[ReviewDocument<'_>],
    target: Option<DocumentId>,
    disk: &impl ReviewDisk,
) -> Vec<ReviewTurnRow> {
    let marks: HashMap<DocumentId, DocumentMarks> = documents
        .iter()
        .map(|d| (d.id, DocumentMarks::of(review, d.id, d.session.document())))
        .collect();
    let turns = review.turns();
    let known: HashMap<u64, ()> = turns.iter().map(|t| (t.id, ())).collect();
    let mut child_turns: HashMap<u64, Vec<u64>> = HashMap::new();
    for turn in turns {
        if turn.parent != 0 && known.contains_key(&turn.parent) {
            child_turns.entry(turn.parent).or_default().push(turn.id);
        }
    }
    let pending_files = review.pending_files();
    let mut out = Vec::new();
    for turn in turns.iter().rev() {
        if turn.parent != 0 && known.contains_key(&turn.parent) {
            continue;
        }
        let mut in_turn: HashMap<u64, bool> = HashMap::from([(turn.id, false)]);
        for child in child_turns.get(&turn.id).into_iter().flatten() {
            in_turn.insert(*child, true);
        }
        let mut changes = Vec::new();
        let mut restorable = false;
        for doc in documents {
            let doc_marks = &marks[&doc.id];
            let current = doc.session.document();
            for change in review.changes(doc.id) {
                let Some(&child) = in_turn.get(&change.turn) else {
                    continue;
                };
                let mut items = Vec::new();
                for (i, item) in change.items.iter().enumerate() {
                    restorable |= !item.undone;
                    let Some(&edited_since) = doc_marks.pending.get(&(change.id, i)) else {
                        continue;
                    };
                    let row = current.row(item.line).map(|r| r + 1);
                    items.push(ReviewItemRow {
                        item: i,
                        title: item_title(item, row),
                        detail: item_detail(item),
                        edited_since,
                    });
                }
                changes.push(ReviewChangeRow {
                    change: change.id,
                    caller: change.caller.clone(),
                    child,
                    name: change.name.clone(),
                    document: doc.id,
                    title: doc.title.clone(),
                    target: target == Some(doc.id),
                    waiting: items.len(),
                    items,
                });
            }
        }
        let files: Vec<ReviewFileRow> = pending_files
            .iter()
            .filter(|f| f.turn == turn.id)
            .map(|f| ReviewFileRow {
                file: f.id,
                caller: f.caller.clone(),
                path: f.shown.clone(),
                is_new: f.before.is_none(),
                detail: file_detail(f, &file_diff_of(f)),
                changed_on_disk: review.changed_on_disk(f, disk),
            })
            .collect();
        restorable =
            restorable || !files.is_empty() || review.checkpoint_files(turn.id, disk).kept > 0;
        if changes.is_empty() && files.is_empty() {
            continue;
        }
        out.push(ReviewTurnRow {
            turn: turn.id,
            number: turn.number,
            label: turn.label.clone(),
            restorable,
            changes,
            files,
        });
    }
    out
}

/// The target tab's turns only: each turn keeps its target changes and its files.
pub fn turns_here(turns: &[ReviewTurnRow]) -> Vec<ReviewTurnRow> {
    turns
        .iter()
        .map(|t| ReviewTurnRow {
            changes: t.changes.iter().filter(|c| c.target).cloned().collect(),
            ..t.clone()
        })
        .filter(|t| !t.changes.is_empty() || !t.files.is_empty())
        .collect()
}

/// Other tabs with waiting changes, in first-seen order.
pub fn turns_elsewhere(turns: &[ReviewTurnRow]) -> Vec<ReviewElsewhereRow> {
    let mut out: Vec<ReviewElsewhereRow> = Vec::new();
    for change in turns.iter().flat_map(|t| &t.changes) {
        if change.target || change.waiting == 0 {
            continue;
        }
        if let Some(row) = out.iter_mut().find(|r| r.document == change.document) {
            row.waiting += change.waiting;
        } else {
            out.push(ReviewElsewhereRow {
                document: change.document,
                title: change.title.clone(),
                waiting: change.waiting,
            });
        }
    }
    out
}

pub fn waiting_in(review: &AiReview, document: DocumentId, current: &SubtitleDocument) -> usize {
    DocumentMarks::of(review, document, current).waiting()
}

/// Sub-agent callers with their waiting counts, sorted, for a tab badge's hover text.
pub fn waiting_by_child(
    review: &AiReview,
    document: DocumentId,
    current: &SubtitleDocument,
) -> Vec<(String, usize)> {
    let marks = DocumentMarks::of(review, document, current);
    let child_turn: HashMap<u64, bool> = review
        .turns()
        .iter()
        .map(|t| (t.id, t.parent != 0))
        .collect();
    let mut by_child: Vec<(String, usize)> = Vec::new();
    let newest = marks.marks.values().map(|m| m.newest);
    for change_id in newest.chain(marks.off_grid_changes.iter().copied()) {
        let Some(change) = review.change(change_id) else {
            continue;
        };
        if !child_turn.get(&change.turn).copied().unwrap_or(false) {
            continue;
        }
        if let Some(entry) = by_child.iter_mut().find(|(c, _)| *c == change.caller) {
            entry.1 += 1;
        } else {
            by_child.push((change.caller.clone(), 1));
        }
    }
    by_child.sort();
    by_child
}

pub fn current_change(
    review: &AiReview,
    document: DocumentId,
    session: &DocumentSession,
) -> Option<ReviewCurrent> {
    let current = session.document();
    let line = session.selection().active?;
    let marks = DocumentMarks::of(review, document, current);
    let found = marks.marks.get(&line)?;
    let lines = marks.lines_in_row_order(current);
    let index = lines.iter().position(|l| *l == line).unwrap_or(0);
    let change = review.change(found.newest)?;
    Some(ReviewCurrent {
        caller: change.caller.clone(),
        name: change.name.clone(),
        index: index + 1,
        count: lines.len(),
        edited_since: found.edited_since,
        inserted: found.before.is_none(),
        before: found
            .before
            .as_ref()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .unwrap_or_default(),
        now: current
            .line(line)
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .unwrap_or_default(),
    })
}

/// The waiting line to select after a step from the active line, wrapping at either end.
pub fn step_target(
    review: &AiReview,
    document: DocumentId,
    session: &DocumentSession,
    direction: i32,
) -> Option<LineId> {
    let current = session.document();
    let lines = DocumentMarks::of(review, document, current).lines_in_row_order(current);
    let row_of = |id: LineId| current.row(id).map_or(0, |r| r + 1);
    let from = session.selection().active.map_or(0, row_of);
    if direction >= 0 {
        lines
            .iter()
            .copied()
            .find(|l| row_of(*l) > from)
            .or_else(|| lines.first().copied())
    } else {
        lines
            .iter()
            .rev()
            .copied()
            .find(|l| row_of(*l) < from)
            .or_else(|| lines.last().copied())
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
        std::fs::write(path, bytes).is_ok()
    }

    fn remove(&mut self, path: &str) -> bool {
        let p = Path::new(path);
        !p.exists() || std::fs::remove_file(p).is_ok()
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewHubChanged;

/// A command asks the strip or the panel to show its edited-since question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewHubAsk {
    Line,
    All(usize),
}

/// App-wide AI review state shared by the Review panel, the line-editor strip, tab badges and the
/// review commands. Views observe it; it notifies on review, workspace and document changes.
pub struct AiReviewHub {
    controller: Arc<ReviewController>,
    features: AiFeatures,
    disk: Arc<Mutex<dyn ReviewDisk + Send>>,
    session_subs: HashMap<DocumentId, Subscription>,
    pending_ask: Option<ReviewHubAsk>,
    _review_subs: Vec<ReviewSubscription>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ReviewHubChanged> for AiReviewHub {}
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
        crate::restore_dialog::RestoreCheckpointView::install(cx);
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
                if this.update(cx, |hub, cx| hub.changed(cx)).is_err() {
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
            session_subs: HashMap::new(),
            pending_ask: None,
            _review_subs: vec![on_review, on_current],
            _subs: subs,
        };
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            hub.watch_sessions(&workspace, cx);
        }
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
        cx.emit(ReviewHubChanged);
        cx.notify();
    }

    fn publish_lines(&self, cx: &mut Context<Self>) {
        let Some(shown) = cx.try_global::<LinesToReviewHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let documents = if self.on() {
            self.controller.with_review(|r| r.documents())
        } else {
            Vec::new()
        };
        let lines = Self::workspace(cx).map_or_else(HashMap::new, |workspace| {
            let workspace = workspace.read(cx);
            documents
                .into_iter()
                .filter_map(|id| {
                    let current = workspace.session(id, cx)?.document();
                    let marks = self
                        .controller
                        .with_review(|review| DocumentMarks::of(review, id, current));
                    Some((id, marks.into_waiting_lines()))
                })
                .collect()
        });
        shown.update(cx, |shown, cx| {
            if shown.replace(lines) {
                cx.notify();
            }
        });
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
        }
        for id in open {
            if self.session_subs.contains_key(&id) {
                continue;
            }
            if let Some(session) = workspace.read(cx).session_entity(id) {
                let sub = cx.observe(&session, |hub, _, cx| hub.changed(cx));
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

    pub fn turns(&self, cx: &App) -> Vec<ReviewTurnRow> {
        if !self.on() {
            return Vec::new();
        }
        let Some(workspace) = Self::workspace(cx) else {
            return Vec::new();
        };
        let ws = workspace.read(cx);
        let documents: Vec<ReviewDocument<'_>> = ws
            .open_documents()
            .iter()
            .filter_map(|&id| {
                Some(ReviewDocument {
                    id,
                    title: document_title(ws, id, cx),
                    session: ws.session(id, cx)?,
                })
            })
            .collect();
        let disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        self.controller.with_review(|review| {
            review_turns(review, &documents, ws.active_document(), &DiskRef(&*disk))
        })
    }

    pub fn waiting_in(&self, document: DocumentId, cx: &App) -> usize {
        if !self.on() {
            return 0;
        }
        let Some(workspace) = Self::workspace(cx) else {
            return 0;
        };
        let Some(session) = workspace.read(cx).session(document, cx) else {
            return 0;
        };
        self.controller
            .with_review(|r| waiting_in(r, document, session.document()))
    }

    pub fn waiting_by_child(&self, document: DocumentId, cx: &App) -> Vec<(String, usize)> {
        if !self.on() {
            return Vec::new();
        }
        let Some(workspace) = Self::workspace(cx) else {
            return Vec::new();
        };
        let Some(session) = workspace.read(cx).session(document, cx) else {
            return Vec::new();
        };
        self.controller
            .with_review(|r| waiting_by_child(r, document, session.document()))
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
        self.changed(cx);
        stayed.is_empty()
    }

    pub fn discard_all_files(&mut self, cx: &mut Context<Self>) {
        self.controller.with_review_mut(|r| r.undo_all_files());
        self.changed(cx);
    }

    /// Waiting items in the target tab plus every staged file, as the panel header and status bar count them.
    pub fn waiting(&self, cx: &App) -> usize {
        Self::target(cx).map_or(0, |d| self.waiting_in(d, cx)) + self.pending_file_count()
    }

    pub fn current(&self, cx: &App) -> Option<ReviewCurrent> {
        if !self.on() {
            return None;
        }
        let document = Self::target(cx)?;
        let session = Self::workspace(cx)?.read(cx).session(document, cx)?;
        self.controller
            .with_review(|r| current_change(r, document, session))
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
                session.document(),
                ReviewTarget {
                    change,
                    item,
                    line: None,
                },
            )
            .len()
        })
    }

    pub fn keep(&mut self, change: Option<u64>, item: Option<usize>, cx: &mut Context<Self>) {
        let Some(document) = self.picked_document(change, cx) else {
            return;
        };
        let Some(workspace) = Self::workspace(cx) else {
            return;
        };
        if let Some(session) = workspace.read(cx).session(document, cx) {
            let current = session.document();
            self.controller.with_review_mut(|r| {
                r.keep(
                    document,
                    current,
                    ReviewTarget {
                        change,
                        item,
                        line: None,
                    },
                );
            });
        }
        if change.is_none() && item.is_none() {
            let mut disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
            self.controller
                .with_review_mut(|r| r.keep_all_files(&mut DiskMut(&mut *disk), false));
        }
        self.changed(cx);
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
        self.changed(cx);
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
            self.changed(cx);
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
                session.document(),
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
            let current = session.document();
            self.controller.with_review_mut(|r| {
                r.keep(
                    document,
                    current,
                    ReviewTarget {
                        line: Some(line),
                        ..ReviewTarget::default()
                    },
                );
            });
        }
        self.changed(cx);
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
            self.controller
                .with_review(|r| step_target(r, document, session, direction))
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
        self.changed(cx);
        match result {
            KeepFileResult::Kept => KeptFile::Kept,
            KeepFileResult::ChangedOnDisk => KeptFile::ChangedOnDisk,
            KeepFileResult::WriteFailed | KeepFileResult::NotWaiting => KeptFile::WriteFailed,
        }
    }

    pub fn undo_file(&mut self, file: u64, cx: &mut Context<Self>) {
        self.controller.with_review_mut(|r| r.undo_file(file));
        self.changed(cx);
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
        self.changed(cx);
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

/// Human data size as Qt's `QLocale::formattedDataSize` (IEC units, two decimals).
fn document_title(ws: &WorkspaceEntity, id: DocumentId, cx: &App) -> String {
    ws.destination(id)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| crate::tr_cx(cx, "documents-untitled").to_string())
}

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
    use hikari_ass::load_ass;
    use hikari_document::{Command, SharedLine};
    use std::collections::BTreeSet;

    const SCRIPT: &[u8] = b"[Script Info]\nTitle: t\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\nDialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";

    struct NoDisk;

    impl ReviewDisk for NoDisk {
        fn read(&self, _path: &str) -> Option<Vec<u8>> {
            None
        }
        fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
            false
        }
        fn remove(&mut self, _path: &str) -> bool {
            false
        }
    }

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

        let docs = [
            ReviewDocument {
                id: here,
                title: "a.ass".into(),
                session: &a,
            },
            ReviewDocument {
                id: there,
                title: "b.ass".into(),
                session: &b,
            },
        ];
        let turns = review_turns(&review, &docs, Some(here), &NoDisk);
        let mine = turns_here(&turns);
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
            turns_elsewhere(&turns),
            vec![ReviewElsewhereRow {
                document: there,
                title: "b.ass".into(),
                waiting: 1
            }]
        );
        assert_eq!(waiting_in(&review, here, a.document()), 2);

        a.set_selection(Selection::single(la[2]));
        assert_eq!(step_target(&review, here, &a, 1), Some(la[0]));
        a.set_selection(Selection::single(la[0]));
        assert_eq!(step_target(&review, here, &a, -1), Some(la[2]));

        set_texts(&mut a, &[(la[0], "mine now")]);
        let current = current_change(&review, here, &a).expect("line 1 still waits");
        assert!(current.edited_since);
        assert_eq!((current.index, current.count), (1, 2));
        assert_eq!(current.before, "one");
    }
}
