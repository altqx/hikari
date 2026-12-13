use crate::ai_review::{
    AiReview, CheckpointDocument, CheckpointFiles, ItemKind, KeepFileResult, ReviewDisk,
    ReviewSessions, ReviewTarget,
};
use crate::file_diff::{FILE_DIFF_DEFAULT_CONTEXT, FileDiff, file_diff};
use hikari_document::{
    CommandRefusal, ContentId, DocumentId, DocumentSession, LineId, SubtitleDocument,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

type Listener = dyn Fn() + Send + Sync;

/// Subscription guard that keeps a [`ReviewController`] listener registered until dropped.
pub struct ReviewSubscription {
    _listener: Arc<Listener>,
}

/// Review status displayed on a subtitle grid row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewLineState {
    None,
    Waiting,
    EditedSince,
}

/// Summary of the pending review state for the active line in the line editor strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentLineReview {
    pub caller: String,
    pub name: String,
    pub count: usize,
    pub before_html: String,
}

/// Summary of one recorded change inside a review turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewChangeSummary {
    pub change: u64,
    pub caller: String,
    pub name: String,
    pub waiting: usize,
    pub total: usize,
}

/// Summary of one review turn for a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewTurnSummary {
    pub turn: u64,
    pub number: usize,
    pub caller: String,
    pub label: String,
    pub changes: Vec<ReviewChangeSummary>,
}

/// Summary row of one staged workspace file waiting in the review panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFileRow {
    pub file: u64,
    pub caller: String,
    pub path: String,
    pub shown: String,
    pub is_new: bool,
    pub detail: String,
    pub changed_on_disk: bool,
}

/// Combined checkpoint preview covering affected subtitle documents and workspace files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckpointSummary {
    pub documents: Vec<CheckpointDocument>,
    pub files: CheckpointFiles,
}

/// Confirmation prompt shown when quitting while AI file writes are still staged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedFilesPrompt {
    pub text: String,
    pub detail: String,
    pub choices: Vec<&'static str>,
}

/// L0 view-model controller over [`AiReview`] with weak-referenced change listeners.
pub struct ReviewController {
    review: Mutex<AiReview>,
    ai_off: AtomicBool,
    current_listeners: Mutex<Vec<Weak<Listener>>>,
    review_listeners: Mutex<Vec<Weak<Listener>>>,
}

impl Default for ReviewController {
    fn default() -> Self {
        Self::new()
    }
}

impl ReviewController {
    pub fn new() -> Self {
        Self {
            review: Mutex::new(AiReview::new()),
            ai_off: AtomicBool::new(false),
            current_listeners: Mutex::new(Vec::new()),
            review_listeners: Mutex::new(Vec::new()),
        }
    }

    pub fn on(&self) -> bool {
        !self.ai_off.load(Ordering::SeqCst)
    }

    pub fn set_ai_off(&self, off: bool) {
        let prev = self.ai_off.swap(off, Ordering::SeqCst);
        if prev != off {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
    }

    pub fn subscribe_current_changed(
        &self,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> ReviewSubscription {
        register_listener(&self.current_listeners, callback)
    }

    pub fn subscribe_review_changed(
        &self,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> ReviewSubscription {
        register_listener(&self.review_listeners, callback)
    }

    pub fn notify_current_changed(&self) {
        fire_listeners(&self.current_listeners);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        document: DocumentId,
        caller_id: &str,
        caller_label: &str,
        name: &str,
        before: &SubtitleDocument,
        previous_step: ContentId,
        session: &DocumentSession,
    ) -> Option<u64> {
        let recorded = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            let before_count = review.changes(document).len();
            review.record(
                document,
                caller_id,
                caller_label,
                name,
                before,
                previous_step,
                session,
            );
            let changes = review.changes(document);
            (changes.len() > before_count)
                .then(|| changes.last().map(|c| c.id))
                .flatten()
        };
        if recorded.is_some() {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
        recorded
    }

    pub fn stage_file(
        &self,
        caller_id: &str,
        caller_label: &str,
        path: impl Into<String>,
        shown: impl Into<String>,
        before: Option<Vec<u8>>,
        after: impl Into<Vec<u8>>,
    ) -> u64 {
        let id = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.stage_file(caller_id, caller_label, path, shown, before, after)
        };
        fire_listeners(&self.review_listeners);
        id
    }

    pub fn waiting(&self, document: DocumentId, current: &SubtitleDocument) -> usize {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review.pending(document, current).len() + review.pending_files().len()
    }

    pub fn status_text(&self, document: DocumentId, current: &SubtitleDocument) -> String {
        let count = self.waiting(document, current);
        if count == 0 || !self.on() {
            String::new()
        } else {
            format!("{count} AI change(s) to review")
        }
    }

    pub fn review_state(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        line: LineId,
    ) -> ReviewLineState {
        if !self.on() {
            return ReviewLineState::None;
        }
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting = false;
        for pending in review.pending(document, current) {
            let Some(change) = review.change(pending.change) else {
                continue;
            };
            let Some(item) = change.items.get(pending.item) else {
                continue;
            };
            if item.kind == ItemKind::Line && item.line == line {
                if pending.edited_since {
                    return ReviewLineState::EditedSince;
                }
                waiting = true;
            }
        }
        if waiting {
            ReviewLineState::Waiting
        } else {
            ReviewLineState::None
        }
    }

    pub fn current_line_review(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        line: LineId,
    ) -> Option<CurrentLineReview> {
        if !self.on() {
            return None;
        }
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        let mut count = 0usize;
        let mut earliest_before: Option<String> = None;
        let mut latest_caller = String::new();
        let mut latest_name = String::new();
        for pending in review.pending(document, current) {
            let Some(change) = review.change(pending.change) else {
                continue;
            };
            let Some(item) = change.items.get(pending.item) else {
                continue;
            };
            if item.kind != ItemKind::Line || item.line != line {
                continue;
            }
            count += 1;
            if earliest_before.is_none() {
                earliest_before = item
                    .before
                    .as_ref()
                    .map(|l| String::from_utf8_lossy(&l.text).into_owned());
            }
            latest_caller = change.caller.clone();
            latest_name = change.name.clone();
        }
        if count == 0 {
            return None;
        }
        let before_html = match earliest_before {
            Some(before) if !before.is_empty() => {
                let mut escaped = String::with_capacity(before.len() + 32);
                escaped.push_str("<s class=\"review-before\">");
                push_html_escaped(&mut escaped, &before);
                escaped.push_str("</s>");
                escaped
            }
            _ => String::new(),
        };
        Some(CurrentLineReview {
            caller: latest_caller,
            name: latest_name,
            count,
            before_html,
        })
    }

    pub fn is_ai_step(&self, document: DocumentId, session: &DocumentSession, step: usize) -> bool {
        let Some(info) = session.step_info(step) else {
            return false;
        };
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review.is_ai_step(document, info.content)
    }

    pub fn turn_before(
        &self,
        document: DocumentId,
        session: &DocumentSession,
        step: usize,
    ) -> Option<u64> {
        let info = session.step_info(step)?;
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review.turn_starting_at(document, info.content)
    }

    pub fn line_edited_since(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        line: LineId,
    ) -> usize {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review
            .edited_since(
                document,
                current,
                ReviewTarget {
                    change: None,
                    item: None,
                    line: Some(line),
                },
            )
            .len()
    }

    pub fn change_edited_since(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        change: u64,
    ) -> usize {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review
            .edited_since(
                document,
                current,
                ReviewTarget {
                    change: Some(change),
                    item: None,
                    line: None,
                },
            )
            .len()
    }

    pub fn change_edited_since_prompt(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        change: u64,
    ) -> Option<String> {
        let count = self.change_edited_since(document, current, change);
        (count > 0).then(|| {
            format!(
                "You changed {count} line(s) after this change. Undo puts the whole change back as it was before the AI, which drops your edits."
            )
        })
    }

    pub fn turns(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
    ) -> Vec<ReviewTurnSummary> {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting_by_change: HashMap<u64, usize> = HashMap::new();
        for pending in review.pending(document, current) {
            *waiting_by_change.entry(pending.change).or_insert(0) += 1;
        }

        let mut turns: Vec<ReviewTurnSummary> = Vec::new();
        let mut index_by_turn: HashMap<u64, usize> = HashMap::new();
        for change in review.changes(document) {
            let summary = ReviewChangeSummary {
                change: change.id,
                caller: change.caller.clone(),
                name: change.name.clone(),
                waiting: waiting_by_change.get(&change.id).copied().unwrap_or(0),
                total: change.items.len(),
            };
            if let Some(&idx) = index_by_turn.get(&change.turn) {
                turns[idx].changes.push(summary);
            } else {
                let (number, caller, label) = review
                    .turn(change.turn)
                    .map(|t| (t.number, t.caller.clone(), t.label.clone()))
                    .unwrap_or_else(|| (turns.len() + 1, change.caller.clone(), String::new()));
                let idx = turns.len();
                index_by_turn.insert(change.turn, idx);
                turns.push(ReviewTurnSummary {
                    turn: change.turn,
                    number,
                    caller,
                    label,
                    changes: vec![summary],
                });
            }
        }
        for file in review.pending_files() {
            if let std::collections::hash_map::Entry::Vacant(entry) = index_by_turn.entry(file.turn)
            {
                let (number, caller, label) = review
                    .turn(file.turn)
                    .map(|t| (t.number, t.caller.clone(), t.label.clone()))
                    .unwrap_or_else(|| (turns.len() + 1, file.caller.clone(), String::new()));
                entry.insert(turns.len());
                turns.push(ReviewTurnSummary {
                    turn: file.turn,
                    number,
                    caller,
                    label,
                    changes: Vec::new(),
                });
            }
        }
        turns
    }

    pub fn waiting_files(&self) -> Vec<String> {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review
            .pending_files()
            .into_iter()
            .map(|f| f.shown.clone())
            .collect()
    }

    pub fn file_rows(&self, disk: &impl ReviewDisk) -> Vec<ReviewFileRow> {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review
            .pending_files()
            .into_iter()
            .map(|f| {
                let is_new = f.before.is_none();
                let diff = file_diff(f.before.as_deref(), &f.after, FILE_DIFF_DEFAULT_CONTEXT);
                let detail = if is_new {
                    if diff.text {
                        format!("New file, {} line(s)", diff.lines)
                    } else {
                        format!("New file, {} bytes", diff.after_bytes)
                    }
                } else if diff.text {
                    format!("Changed, +{} \u{2212}{} lines", diff.added, diff.removed)
                } else {
                    format!(
                        "Changed, {} -> {} bytes",
                        diff.before_bytes, diff.after_bytes
                    )
                };
                ReviewFileRow {
                    file: f.id,
                    caller: f.caller.clone(),
                    path: f.path.clone(),
                    shown: f.shown.clone(),
                    is_new,
                    detail,
                    changed_on_disk: review.changed_on_disk(f, disk),
                }
            })
            .collect()
    }

    pub fn file_diff(&self, id: u64) -> Option<FileDiff> {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        let file = review.file(id)?;
        Some(file_diff(
            file.before.as_deref(),
            &file.after,
            FILE_DIFF_DEFAULT_CONTEXT,
        ))
    }

    pub fn keep_file(&self, id: u64, disk: &mut impl ReviewDisk, force: bool) -> KeepFileResult {
        let result = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.keep_file(id, disk, force)
        };
        if result == KeepFileResult::Kept {
            fire_listeners(&self.review_listeners);
        }
        result
    }

    pub fn undo_file(&self, id: u64) -> bool {
        let undone = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.undo_file(id)
        };
        if undone {
            fire_listeners(&self.review_listeners);
        }
        undone
    }

    pub fn keep(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        change: Option<u64>,
        item: Option<usize>,
    ) {
        {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.keep(
                document,
                current,
                ReviewTarget {
                    change,
                    item,
                    line: None,
                },
            );
        }
        fire_listeners(&self.review_listeners);
    }

    pub fn keep_line(&self, document: DocumentId, current: &SubtitleDocument, line: LineId) {
        {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.keep(
                document,
                current,
                ReviewTarget {
                    change: None,
                    item: None,
                    line: Some(line),
                },
            );
        }
        fire_listeners(&self.review_listeners);
        fire_listeners(&self.current_listeners);
    }

    pub fn keep_all(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        disk: &mut impl ReviewDisk,
        force: bool,
    ) -> Vec<String> {
        let stayed = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.keep(document, current, ReviewTarget::default());
            review.keep_all_files(disk, force)
        };
        fire_listeners(&self.review_listeners);
        fire_listeners(&self.current_listeners);
        stayed
    }

    pub fn undo(
        &self,
        document: DocumentId,
        session: &mut DocumentSession,
        change: Option<u64>,
        item: Option<usize>,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let undone = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.undo(
                document,
                session,
                ReviewTarget {
                    change,
                    item,
                    line: None,
                },
                force,
            )?
        };
        if undone {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
        Ok(undone)
    }

    pub fn undo_line(
        &self,
        document: DocumentId,
        session: &mut DocumentSession,
        line: LineId,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let undone = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.undo(
                document,
                session,
                ReviewTarget {
                    change: None,
                    item: None,
                    line: Some(line),
                },
                force,
            )?
        };
        if undone {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
        Ok(undone)
    }

    pub fn undo_all(
        &self,
        document: DocumentId,
        session: &mut DocumentSession,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let undone = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            let doc_undone = review.undo(document, session, ReviewTarget::default(), force)?;
            let had_files = !review.pending_files().is_empty();
            review.undo_all_files();
            doc_undone || had_files
        };
        if undone {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
        Ok(undone)
    }

    pub fn checkpoint(
        &self,
        turn: u64,
        sessions: &impl ReviewSessions,
        disk: &impl ReviewDisk,
    ) -> CheckpointSummary {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        CheckpointSummary {
            documents: review.checkpoint(turn, sessions),
            files: review.checkpoint_files(turn, disk),
        }
    }

    pub fn restore(
        &self,
        turn: u64,
        sessions: &mut impl ReviewSessions,
        disk: &mut impl ReviewDisk,
        force: bool,
    ) -> Result<Vec<String>, CommandRefusal> {
        let stayed = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.restore(turn, sessions, force)?;
            review.restore_files(turn, disk, force)
        };
        fire_listeners(&self.review_listeners);
        fire_listeners(&self.current_listeners);
        Ok(stayed)
    }

    pub fn staged_files_quit_prompt(&self) -> Option<StagedFilesPrompt> {
        let files = self.waiting_files();
        if files.is_empty() {
            return None;
        }
        let mut lines: Vec<String> = files.iter().take(10).cloned().collect();
        if files.len() > 10 {
            lines.push(format!("and {} more", files.len() - 10));
        }
        Some(StagedFilesPrompt {
            text: String::from("Keep the AI\u{2019}s file changes?"),
            detail: lines.join("\n"),
            choices: vec!["keep", "discard", "cancel"],
        })
    }

    pub fn forget(&self, document: DocumentId) {
        {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.forget(document);
        }
        fire_listeners(&self.review_listeners);
    }

    pub fn with_review<R>(&self, f: impl FnOnce(&AiReview) -> R) -> R {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        f(&review)
    }

    pub fn with_review_mut<R>(&self, f: impl FnOnce(&mut AiReview) -> R) -> R {
        let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut review)
    }
}

fn push_html_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

fn register_listener(
    slot: &Mutex<Vec<Weak<Listener>>>,
    callback: impl Fn() + Send + Sync + 'static,
) -> ReviewSubscription {
    let listener: Arc<Listener> = Arc::new(callback);
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|w| w.strong_count() > 0);
    guard.push(Arc::downgrade(&listener));
    ReviewSubscription {
        _listener: listener,
    }
}

fn fire_listeners(slot: &Mutex<Vec<Weak<Listener>>>) {
    let live: Vec<Arc<Listener>> = {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::with_capacity(guard.len());
        guard.retain(|w| {
            if let Some(cb) = w.upgrade() {
                out.push(cb);
                true
            } else {
                false
            }
        });
        out
    };
    for callback in live {
        callback();
    }
}
