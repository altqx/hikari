use hikari_document::{
    Command, CommandRefusal, ContentId, DocumentId, DocumentSession, Line, LineId, SessionSerial,
    SharedLine, SubtitleDocument, same_line_fields,
};
use hikari_subtitle::{
    AttachmentKind, Record, SectionKind, attachment_bytes, attachments, decode_styles,
    style_raw_fields,
};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Line,
    Style,
    Info,
    Attachment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewItem {
    pub kind: ItemKind,
    pub line: LineId,
    pub before: Option<Line>,
    pub after: Option<Line>,
    pub before_next: Option<LineId>,
    pub before_row: usize,
    pub moved: bool,
    pub key: Vec<u8>,
    pub style_before: Option<Vec<Vec<u8>>>,
    pub style_after: Option<Vec<Vec<u8>>>,
    pub info_before: Option<Vec<u8>>,
    pub info_after: Option<Vec<u8>>,
    pub attachment_kind: Option<AttachmentKind>,
    pub attachment_before: Option<Vec<u8>>,
    pub attachment_after: Option<Vec<u8>>,
    pub settled: bool,
    pub undone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewChange {
    pub id: u64,
    pub turn: u64,
    pub document: DocumentId,
    pub caller: String,
    pub name: String,
    pub session: SessionSerial,
    pub previous: ContentId,
    pub step: ContentId,
    pub items: Vec<ReviewItem>,
}

impl ReviewChange {
    fn is_undone_in(&self, session: &DocumentSession) -> bool {
        self.session == session.serial() && !session.builds_on(self.previous, self.step)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewTurn {
    pub id: u64,
    pub number: usize,
    pub caller: String,
    pub label: String,
    pub parent: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingItem {
    pub change: u64,
    pub item: usize,
    pub edited_since: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReviewTarget {
    pub change: Option<u64>,
    pub item: Option<usize>,
    pub line: Option<LineId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckpointDocument {
    pub document: DocumentId,
    pub lines: usize,
    pub others: usize,
    pub edited_since: Vec<LineId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub id: u64,
    pub turn: u64,
    pub caller: String,
    pub path: String,
    pub shown: String,
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
    pub settled: bool,
    pub undone: bool,
    pub replaced_by: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepFileResult {
    Kept,
    ChangedOnDisk,
    WriteFailed,
    NotWaiting,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckpointFiles {
    pub staged: usize,
    pub kept: usize,
    pub changed_since: Vec<String>,
}

/// Host lookup for open document sessions during checkpoint inspection and restore.
pub trait ReviewSessions {
    fn session(&self, id: DocumentId) -> Option<&DocumentSession>;
    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession>;
}

impl ReviewSessions for BTreeMap<DocumentId, DocumentSession> {
    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.get(&id)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.get_mut(&id)
    }
}

impl ReviewSessions for HashMap<DocumentId, DocumentSession> {
    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.get(&id)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.get_mut(&id)
    }
}

/// Host disk port for reading, writing, and removing staged files.
pub trait ReviewDisk {
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    fn write(&mut self, path: &str, bytes: &[u8]) -> bool;
    fn remove(&mut self, path: &str) -> bool;
}

struct OpenTurn {
    turn: u64,
    parent: u64,
    last: Vec<(DocumentId, ContentId)>,
}

/// Tracks reviewed AI edits across open subtitle documents and staged workspace files.
#[derive(Default)]
pub struct AiReview {
    next_id: u64,
    turns: Vec<ReviewTurn>,
    changes: Vec<ReviewChange>,
    files: Vec<FileChange>,
    open: Vec<(String, OpenTurn)>,
    files_changed: Option<Box<dyn FnMut() + Send>>,
}

impl AiReview {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            turns: Vec::new(),
            changes: Vec::new(),
            files: Vec::new(),
            open: Vec::new(),
            files_changed: None,
        }
    }

    pub fn set_files_changed(&mut self, callback: Option<Box<dyn FnMut() + Send>>) {
        self.files_changed = callback;
    }

    fn take_id(&mut self) -> u64 {
        if self.next_id == 0 {
            self.next_id = 1;
        }
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn begin_turn(
        &mut self,
        caller: impl Into<String>,
        label: impl Into<String>,
        parent: u64,
    ) -> u64 {
        let caller = caller.into();
        let id = self.take_id();
        let number = self.turns.len() + 1;
        self.turns.push(ReviewTurn {
            id,
            number,
            caller: caller.clone(),
            label: label.into(),
            parent,
        });
        if let Some((_, open)) = self.open.iter_mut().find(|(c, _)| c == &caller) {
            *open = OpenTurn {
                turn: id,
                parent,
                last: Vec::new(),
            };
        } else {
            self.open.push((
                caller,
                OpenTurn {
                    turn: id,
                    parent,
                    last: Vec::new(),
                },
            ));
        }
        id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        document: DocumentId,
        caller_id: &str,
        caller_label: &str,
        name: impl Into<String>,
        before: &SubtitleDocument,
        previous: ContentId,
        session: &DocumentSession,
    ) {
        let items = diff_documents(before, session.document());
        if items.is_empty() {
            return;
        }
        let open_pos = self.open.iter().position(|(c, _)| c == caller_id);
        let fresh = match open_pos {
            None => true,
            Some(pos) => self.open[pos]
                .1
                .last
                .iter()
                .find(|(doc, _)| *doc == document)
                .is_some_and(|(_, last)| *last != previous),
        };
        if fresh {
            let parent = open_pos.map_or(0, |pos| self.open[pos].1.parent);
            self.begin_turn(caller_id, caller_label, parent);
        }
        let open_pos = self
            .open
            .iter()
            .position(|(c, _)| c == caller_id)
            .expect("open turn created above");
        let step = session.content_id();
        let turn_id = {
            let turn = &mut self.open[open_pos].1;
            if let Some((_, last)) = turn.last.iter_mut().find(|(doc, _)| *doc == document) {
                *last = step;
            } else {
                turn.last.push((document, step));
            }
            turn.turn
        };
        let id = self.take_id();
        self.changes.push(ReviewChange {
            id,
            turn: turn_id,
            document,
            caller: caller_label.to_owned(),
            name: name.into(),
            session: session.serial(),
            previous,
            step,
            items,
        });
    }

    pub fn turns(&self) -> &[ReviewTurn] {
        &self.turns
    }

    pub fn turn(&self, id: u64) -> Option<&ReviewTurn> {
        self.turns.iter().find(|t| t.id == id)
    }

    pub fn change(&self, id: u64) -> Option<&ReviewChange> {
        self.changes.iter().find(|c| c.id == id)
    }

    pub fn changes(&self, document: DocumentId) -> Vec<&ReviewChange> {
        self.changes
            .iter()
            .filter(|c| c.document == document)
            .collect()
    }

    pub fn pending(&self, document: DocumentId, session: &DocumentSession) -> Vec<PendingItem> {
        let mine: Vec<&ReviewChange> = self
            .changes
            .iter()
            .filter(|c| c.document == document)
            .collect();
        live_items(&mine, session, |item| !item.settled)
            .into_iter()
            .map(|live| PendingItem {
                change: mine[live.change].id,
                item: live.item,
                edited_since: live.edited_since,
            })
            .collect()
    }

    pub fn pending_lines(&self, document: DocumentId, session: &DocumentSession) -> usize {
        let mut lines = BTreeSet::new();
        for p in self.pending(document, session) {
            if let Some(change) = self.change(p.change)
                && change.items[p.item].kind == ItemKind::Line
            {
                lines.insert(change.items[p.item].line.0);
            }
        }
        lines.len()
    }

    /// The history steps AI made in `document`, with the number of the turn a step began.
    pub fn ai_steps(&self, document: DocumentId) -> HashMap<ContentId, Option<usize>> {
        let mut seen = HashSet::new();
        let mut steps = HashMap::new();
        for change in self.changes.iter().filter(|c| c.document == document) {
            let number = steps.entry(change.step).or_insert(None);
            if seen.insert(change.turn) && number.is_none() {
                *number = self.turn(change.turn).map(|turn| turn.number);
            }
        }
        steps
    }

    pub fn keep(&mut self, document: DocumentId, session: &DocumentSession, target: ReviewTarget) {
        let picks = self.waiting_indices(document, session, target);
        for (change_idx, item_idx) in picks {
            self.changes[change_idx].items[item_idx].settled = true;
        }
    }

    pub fn edited_since(
        &self,
        document: DocumentId,
        session: &DocumentSession,
        target: ReviewTarget,
    ) -> Vec<PendingItem> {
        self.pending(document, session)
            .into_iter()
            .filter(|p| {
                p.edited_since
                    && target.change.is_none_or(|c| p.change == c)
                    && target.item.is_none_or(|i| p.item == i)
                    && target.line.is_none_or(|line| {
                        self.change(p.change)
                            .is_some_and(|c| on_line(&c.items[p.item], line))
                    })
            })
            .collect()
    }

    pub fn undo(
        &mut self,
        document: DocumentId,
        session: &mut DocumentSession,
        target: ReviewTarget,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let current = session.document();
        let skip: HashSet<(u64, usize)> = self
            .edited_since(document, session, target)
            .into_iter()
            .map(|p| (p.change, p.item))
            .collect();
        let picked: Vec<(usize, usize)> = self
            .waiting_indices(document, session, target)
            .into_iter()
            .filter(|&(change_idx, item_idx)| {
                force || !skip.contains(&(self.changes[change_idx].id, item_idx))
            })
            .collect();
        if picked.is_empty() {
            return Ok(false);
        }

        let command_name = {
            let first_change = &self.changes[picked[0].0];
            let first_item = &first_change.items[picked[0].1];
            if let Some(line) = target.line {
                format!(
                    "Undo {} change to Line {}",
                    first_change.caller,
                    row_of(current, line)
                )
            } else if target.change.is_none() {
                "Undo all AI changes".to_owned()
            } else if target.item.is_none() {
                format!("Undo {}: {}", first_change.caller, first_change.name)
            } else if first_item.kind == ItemKind::Line && first_item.after.is_some() {
                format!(
                    "Undo {} change to Line {}",
                    first_change.caller,
                    row_of(current, first_item.line)
                )
            } else if first_item.kind == ItemKind::Line {
                format!("Undo {} deletion of a Line", first_change.caller)
            } else if first_item.kind == ItemKind::Style {
                format!(
                    "Undo {} change to Style {}",
                    first_change.caller,
                    String::from_utf8_lossy(&first_item.key)
                )
            } else if first_item.kind == ItemKind::Attachment {
                format!(
                    "Undo {} change to Attachment {}",
                    first_change.caller,
                    String::from_utf8_lossy(&first_item.key)
                )
            } else {
                format!(
                    "Undo {} change to Script Info {}",
                    first_change.caller,
                    String::from_utf8_lossy(&first_item.key)
                )
            }
        };

        let newest_first = by_change_newest_first(&self.changes, &picked);
        let command = Command::new(
            command_name.into_bytes(),
            session.revision(),
            BTreeSet::new(),
            false,
            |doc: &mut SubtitleDocument| undo_items(doc, &newest_first),
        );
        session.run_keeping_marks(command)?;
        for (change_idx, item_idx) in picked {
            let item = &mut self.changes[change_idx].items[item_idx];
            item.settled = true;
            item.undone = true;
        }
        Ok(true)
    }

    pub fn checkpoint(&self, turn: u64, sessions: &impl ReviewSessions) -> Vec<CheckpointDocument> {
        let mut documents = Vec::new();
        for c in &self.changes {
            if c.turn >= turn && !documents.contains(&c.document) {
                documents.push(c.document);
            }
        }
        let mut out = Vec::new();
        for document in documents {
            let Some(session) = sessions.session(document) else {
                continue;
            };
            let mine: Vec<&ReviewChange> = self
                .changes
                .iter()
                .filter(|c| c.document == document && c.turn >= turn)
                .collect();
            let mut entry = CheckpointDocument {
                document,
                lines: 0,
                others: 0,
                edited_since: Vec::new(),
            };
            let mut lines = BTreeSet::new();
            let mut edited = HashSet::new();
            for live in live_items(&mine, session, |item| !item.undone) {
                let item = &mine[live.change].items[live.item];
                if item.kind != ItemKind::Line {
                    entry.others += 1;
                    continue;
                }
                lines.insert(item.line.0);
                if live.edited_since && edited.insert(item.line.0) {
                    entry.edited_since.push(item.line);
                }
            }
            entry.lines = lines.len();
            if entry.lines > 0 || entry.others > 0 {
                out.push(entry);
            }
        }
        out
    }

    pub fn restore(
        &mut self,
        turn: u64,
        sessions: &mut impl ReviewSessions,
        force: bool,
    ) -> Result<usize, CommandRefusal> {
        let turn_number = self.turn(turn).map_or(0, |t| t.number);
        let mut documents = Vec::new();
        for c in &self.changes {
            if c.turn >= turn && !documents.contains(&c.document) {
                documents.push(c.document);
            }
        }
        let mut restored = 0;
        for document in documents {
            let Some(session) = sessions.session_mut(document) else {
                continue;
            };
            let mine_indices: Vec<usize> = self
                .changes
                .iter()
                .enumerate()
                .filter_map(|(idx, c)| (c.document == document && c.turn >= turn).then_some(idx))
                .collect();
            let mine: Vec<&ReviewChange> =
                mine_indices.iter().map(|&idx| &self.changes[idx]).collect();
            let live: Vec<Live> = live_items(&mine, session, |item| !item.undone)
                .into_iter()
                .filter(|l| force || !l.edited_since)
                .collect();
            if live.is_empty() {
                continue;
            }
            let picked: Vec<(usize, usize)> = live
                .iter()
                .map(|l| (mine_indices[l.change], l.item))
                .collect();
            let newest_first = by_change_newest_first(&self.changes, &picked);
            let command = Command::new(
                format!("Restore checkpoint before turn {turn_number}").into_bytes(),
                session.revision(),
                BTreeSet::new(),
                false,
                |doc: &mut SubtitleDocument| undo_items(doc, &newest_first),
            );
            session.run_keeping_marks(command)?;
            for (change_idx, item_idx) in picked {
                let item = &mut self.changes[change_idx].items[item_idx];
                item.settled = true;
                item.undone = true;
            }
            restored += 1;
        }
        Ok(restored)
    }

    pub fn documents(&self) -> Vec<DocumentId> {
        let out: BTreeSet<DocumentId> = self.changes.iter().map(|c| c.document).collect();
        out.into_iter().collect()
    }

    pub fn forget(&mut self, document: DocumentId) {
        self.changes.retain(|c| c.document != document);
        for (_, open) in &mut self.open {
            open.last.retain(|(doc, _)| *doc != document);
        }
    }

    pub fn stage_file(
        &mut self,
        caller_id: &str,
        caller_label: &str,
        path: impl Into<String>,
        shown: impl Into<String>,
        mut before: Option<Vec<u8>>,
        after: impl Into<Vec<u8>>,
    ) -> u64 {
        let turn = self.open_turn(caller_id, caller_label);
        let id = self.take_id();
        let path = path.into();
        for earlier in &mut self.files {
            if earlier.path == path && !earlier.settled && earlier.replaced_by == 0 {
                earlier.replaced_by = id;
                before = earlier.before.clone();
            }
        }
        self.files.push(FileChange {
            id,
            turn,
            caller: caller_label.to_owned(),
            path,
            shown: shown.into(),
            before,
            after: after.into(),
            settled: false,
            undone: false,
            replaced_by: 0,
        });
        self.notify_files_changed();
        id
    }

    pub fn file(&self, id: u64) -> Option<&FileChange> {
        self.files.iter().find(|f| f.id == id)
    }

    pub fn pending_files(&self) -> Vec<&FileChange> {
        self.files
            .iter()
            .filter(|f| !f.settled && f.replaced_by == 0)
            .collect()
    }

    pub fn staged(&self, path: &str) -> Option<&[u8]> {
        self.pending_files()
            .into_iter()
            .find(|f| f.path == path)
            .map(|f| f.after.as_slice())
    }

    pub fn changed_on_disk(&self, change: &FileChange, disk: &impl ReviewDisk) -> bool {
        disk.read(&change.path) != change.before
    }

    pub fn keep_file(
        &mut self,
        id: u64,
        disk: &mut impl ReviewDisk,
        force: bool,
    ) -> KeepFileResult {
        let Some(idx) = self.files.iter().position(|f| f.id == id) else {
            return KeepFileResult::NotWaiting;
        };
        if self.files[idx].settled || self.files[idx].replaced_by != 0 {
            return KeepFileResult::NotWaiting;
        }
        if !force && disk.read(&self.files[idx].path) != self.files[idx].before {
            return KeepFileResult::ChangedOnDisk;
        }
        if !disk.write(&self.files[idx].path, &self.files[idx].after) {
            return KeepFileResult::WriteFailed;
        }
        settle_file_chain(&mut self.files, idx, false);
        self.notify_files_changed();
        KeepFileResult::Kept
    }

    pub fn undo_file(&mut self, id: u64) -> bool {
        let Some(idx) = self.files.iter().position(|f| f.id == id) else {
            return false;
        };
        if self.files[idx].settled || self.files[idx].replaced_by != 0 {
            return false;
        }
        settle_file_chain(&mut self.files, idx, true);
        self.notify_files_changed();
        true
    }

    pub fn keep_all_files(&mut self, disk: &mut impl ReviewDisk, force: bool) -> Vec<String> {
        let ids: Vec<u64> = self.pending_files().iter().map(|f| f.id).collect();
        let mut stayed = Vec::new();
        for id in ids {
            if self.keep_file(id, disk, force) != KeepFileResult::Kept
                && let Some(file) = self.file(id)
            {
                stayed.push(file.path.clone());
            }
        }
        stayed
    }

    pub fn undo_all_files(&mut self) {
        let ids: Vec<u64> = self.pending_files().iter().map(|f| f.id).collect();
        for id in ids {
            self.undo_file(id);
        }
    }

    pub fn checkpoint_files(&self, turn: u64, disk: &impl ReviewDisk) -> CheckpointFiles {
        let mut out = CheckpointFiles::default();
        for f in self.pending_files() {
            if f.turn >= turn {
                out.staged += 1;
            }
        }
        for k in kept_from(&self.files, turn) {
            out.kept += 1;
            let newest = &self.files[k.newest];
            if disk.read(&newest.path).as_deref() != Some(newest.after.as_slice()) {
                out.changed_since.push(newest.path.clone());
            }
        }
        out
    }

    pub fn newest_turn_with_kept_files(&self) -> Option<u64> {
        self.files
            .iter()
            .filter(|f| f.settled && !f.undone)
            .map(|f| f.turn)
            .max()
    }

    pub fn restore_files(
        &mut self,
        turn: u64,
        disk: &mut impl ReviewDisk,
        force: bool,
    ) -> Vec<String> {
        let mut stayed = Vec::new();
        let kept = kept_from(&self.files, turn);
        for k in kept {
            let path = self.files[k.newest].path.clone();
            let expected_after = self.files[k.newest].after.clone();
            if !force && disk.read(&path).as_deref() != Some(expected_after.as_slice()) {
                stayed.push(path);
                continue;
            }
            let ok = match &k.restore {
                Some(bytes) => disk.write(&path, bytes),
                None => disk.remove(&path),
            };
            if !ok {
                stayed.push(path);
                continue;
            }
            for f in &mut self.files {
                if f.path == path && f.turn >= turn && f.settled && !f.undone {
                    f.undone = true;
                }
            }
        }
        let mut unreplace_ids = Vec::new();
        for f in &mut self.files {
            if f.turn >= turn && !f.settled {
                f.settled = true;
                f.undone = true;
                unreplace_ids.push(f.id);
            }
        }
        for id in unreplace_ids {
            for earlier in &mut self.files {
                if earlier.replaced_by == id && earlier.turn < turn {
                    earlier.replaced_by = 0;
                }
            }
        }
        self.notify_files_changed();
        stayed
    }

    fn open_turn(&mut self, caller_id: &str, caller_label: &str) -> u64 {
        if let Some((_, open)) = self.open.iter().find(|(c, _)| c == caller_id) {
            open.turn
        } else {
            self.begin_turn(caller_id, caller_label, 0)
        }
    }

    fn notify_files_changed(&mut self) {
        if let Some(cb) = self.files_changed.as_mut() {
            cb();
        }
    }

    fn waiting_indices(
        &self,
        document: DocumentId,
        session: &DocumentSession,
        target: ReviewTarget,
    ) -> Vec<(usize, usize)> {
        let mine_indices: Vec<usize> = self
            .changes
            .iter()
            .enumerate()
            .filter_map(|(idx, c)| (c.document == document).then_some(idx))
            .collect();
        let mine: Vec<&ReviewChange> = mine_indices.iter().map(|&idx| &self.changes[idx]).collect();
        let mut out = Vec::new();
        for live in live_items(&mine, session, |item| !item.settled) {
            let change_idx = mine_indices[live.change];
            let change = &self.changes[change_idx];
            if target.change.is_some_and(|id| change.id != id) {
                continue;
            }
            if target.item.is_some_and(|i| live.item != i) {
                continue;
            }
            if target
                .line
                .is_some_and(|line| !on_line(&change.items[live.item], line))
            {
                continue;
            }
            out.push((change_idx, live.item));
        }
        out
    }
}

fn settle_file_chain(files: &mut [FileChange], start_idx: usize, undone: bool) {
    let mut current = Some(start_idx);
    while let Some(idx) = current {
        files[idx].settled = true;
        files[idx].undone = undone;
        let id = files[idx].id;
        current = files.iter().position(|f| f.replaced_by == id);
    }
}

struct KeptPath {
    oldest: usize,
    newest: usize,
    restore: Option<Vec<u8>>,
}

fn kept_from(files: &[FileChange], turn: u64) -> Vec<KeptPath> {
    let mut out: Vec<KeptPath> = Vec::new();
    for (idx, f) in files.iter().enumerate() {
        if f.turn < turn || !f.settled || f.undone {
            continue;
        }
        if let Some(here) = out.iter_mut().find(|k| files[k.oldest].path == f.path) {
            if f.id < files[here.oldest].id {
                here.oldest = idx;
            }
            if f.id > files[here.newest].id {
                here.newest = idx;
            }
        } else {
            out.push(KeptPath {
                oldest: idx,
                newest: idx,
                restore: None,
            });
        }
    }
    for k in &mut out {
        let oldest = &files[k.oldest];
        let earlier = files.iter().find(|f| f.replaced_by == oldest.id);
        k.restore = match earlier {
            Some(e) if e.turn < turn => Some(e.after.clone()),
            _ => oldest.before.clone(),
        };
    }
    out
}

fn styles_of(document: &SubtitleDocument) -> BTreeMap<Vec<u8>, Vec<Vec<u8>>> {
    let mut out = BTreeMap::new();
    for style in decode_styles(document) {
        out.entry(style.name.clone())
            .or_insert_with(|| style_raw_fields(&style));
    }
    out
}

fn info_of(document: &SubtitleDocument) -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut out = BTreeMap::new();
    for section in document.parts().sections.iter() {
        if section.kind == SectionKind::ScriptInfo {
            for record in section.records.iter() {
                if let Record::Property(p) = record {
                    out.insert(p.key.clone(), p.value.clone());
                }
            }
        }
    }
    out
}

type AttachmentMap = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

fn kind_tag(kind: AttachmentKind) -> u8 {
    match kind {
        AttachmentKind::Font => 0,
        AttachmentKind::Graphic => 1,
    }
}

fn tag_kind(tag: u8) -> AttachmentKind {
    match tag {
        0 => AttachmentKind::Font,
        _ => AttachmentKind::Graphic,
    }
}

fn attachments_of(doc: &SubtitleDocument) -> AttachmentMap {
    let mut out = BTreeMap::new();
    for (idx, item) in attachments(doc.parts()).into_iter().enumerate() {
        out.insert(
            (kind_tag(item.kind), item.name),
            attachment_bytes(doc.parts(), idx),
        );
    }
    out
}

fn moved_lines(before: &[&Line], after: &[&Line]) -> HashSet<LineId> {
    let before_at: HashMap<u64, usize> = before
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id.0, i))
        .collect();
    let mut common: Vec<(usize, LineId)> = Vec::new();
    for l in after {
        if let Some(&idx) = before_at.get(&l.id.0) {
            common.push((idx, l.id));
        }
    }
    let mut tails: Vec<usize> = Vec::new();
    let mut tail_at: Vec<usize> = Vec::new();
    let mut previous = vec![common.len(); common.len()];
    for (i, &(idx, _)) in common.iter().enumerate() {
        let slot = tails.partition_point(|&v| v < idx);
        if slot == tails.len() {
            tails.push(idx);
            tail_at.push(i);
        } else {
            tails[slot] = idx;
            tail_at[slot] = i;
        }
        if slot > 0 {
            previous[i] = tail_at[slot - 1];
        }
    }
    let mut moved: HashSet<LineId> = common.iter().map(|&(_, id)| id).collect();
    let mut cur = tail_at.last().copied().unwrap_or(common.len());
    while cur < common.len() {
        moved.remove(&common[cur].1);
        cur = previous[cur];
    }
    moved
}

fn diff_documents(before_doc: &SubtitleDocument, after_doc: &SubtitleDocument) -> Vec<ReviewItem> {
    let before: Vec<&Line> = before_doc.lines().map(|l| &**l).collect();
    let after: Vec<&Line> = after_doc.lines().map(|l| &**l).collect();
    let before_at: HashMap<u64, usize> = before
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id.0, i))
        .collect();
    let moved = moved_lines(&before, &after);
    let next_in_before = |i: usize| before.get(i + 1).map(|l| l.id);

    let mut items = Vec::new();
    let mut kept = HashSet::new();
    for line in &after {
        match before_at.get(&line.id.0).copied() {
            None => {
                items.push(ReviewItem {
                    kind: ItemKind::Line,
                    line: line.id,
                    before: None,
                    after: Some((*line).clone()),
                    before_next: None,
                    before_row: 0,
                    moved: false,
                    key: Vec::new(),
                    style_before: None,
                    style_after: None,
                    info_before: None,
                    info_after: None,
                    attachment_kind: None,
                    attachment_before: None,
                    attachment_after: None,
                    settled: false,
                    undone: false,
                });
            }
            Some(idx) => {
                kept.insert(line.id.0);
                let old = before[idx];
                let is_moved = moved.contains(&line.id);
                if is_moved || !same_line_fields(old, line) {
                    items.push(ReviewItem {
                        kind: ItemKind::Line,
                        line: line.id,
                        before: Some(old.clone()),
                        after: Some((*line).clone()),
                        before_next: next_in_before(idx),
                        before_row: idx,
                        moved: is_moved,
                        key: Vec::new(),
                        style_before: None,
                        style_after: None,
                        info_before: None,
                        info_after: None,
                        attachment_kind: None,
                        attachment_before: None,
                        attachment_after: None,
                        settled: false,
                        undone: false,
                    });
                }
            }
        }
    }
    for (i, old) in before.iter().enumerate() {
        if !kept.contains(&old.id.0) {
            items.push(ReviewItem {
                kind: ItemKind::Line,
                line: old.id,
                before: Some((*old).clone()),
                after: None,
                before_next: next_in_before(i),
                before_row: i,
                moved: false,
                key: Vec::new(),
                style_before: None,
                style_after: None,
                info_before: None,
                info_after: None,
                attachment_kind: None,
                attachment_before: None,
                attachment_after: None,
                settled: false,
                undone: false,
            });
        }
    }

    let styles_before = styles_of(before_doc);
    let styles_after = styles_of(after_doc);
    let style_names: BTreeSet<&Vec<u8>> = styles_before.keys().chain(styles_after.keys()).collect();
    for name in style_names {
        let was = styles_before.get(name).cloned();
        let is = styles_after.get(name).cloned();
        if was != is {
            items.push(ReviewItem {
                kind: ItemKind::Style,
                line: LineId::default(),
                before: None,
                after: None,
                before_next: None,
                before_row: 0,
                moved: false,
                key: name.clone(),
                style_before: was,
                style_after: is,
                info_before: None,
                info_after: None,
                attachment_kind: None,
                attachment_before: None,
                attachment_after: None,
                settled: false,
                undone: false,
            });
        }
    }

    let info_before = info_of(before_doc);
    let info_after = info_of(after_doc);
    let info_keys: BTreeSet<&Vec<u8>> = info_before.keys().chain(info_after.keys()).collect();
    for key in info_keys {
        let was = info_before.get(key).cloned();
        let is = info_after.get(key).cloned();
        if was != is {
            items.push(ReviewItem {
                kind: ItemKind::Info,
                line: LineId::default(),
                before: None,
                after: None,
                before_next: None,
                before_row: 0,
                moved: false,
                key: key.clone(),
                style_before: None,
                style_after: None,
                info_before: was,
                info_after: is,
                attachment_kind: None,
                attachment_before: None,
                attachment_after: None,
                settled: false,
                undone: false,
            });
        }
    }

    let attachments_before = attachments_of(before_doc);
    let attachments_after = attachments_of(after_doc);
    let attachment_keys: BTreeSet<&(u8, Vec<u8>)> = attachments_before
        .keys()
        .chain(attachments_after.keys())
        .collect();
    for key in attachment_keys {
        let was = attachments_before.get(key).cloned();
        let is = attachments_after.get(key).cloned();
        if was != is {
            items.push(ReviewItem {
                kind: ItemKind::Attachment,
                line: LineId::default(),
                before: None,
                after: None,
                before_next: None,
                before_row: 0,
                moved: false,
                key: key.1.clone(),
                style_before: None,
                style_after: None,
                info_before: None,
                info_after: None,
                attachment_kind: Some(tag_kind(key.0)),
                attachment_before: was,
                attachment_after: is,
                settled: false,
                undone: false,
            });
        }
    }

    items
}

fn on_line(item: &ReviewItem, line: LineId) -> bool {
    item.kind == ItemKind::Line && item.line == line
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ItemKey {
    Line(LineId),
    Style(Vec<u8>),
    Info(Vec<u8>),
    Attachment(u8, Vec<u8>),
}

fn key_of(item: &ReviewItem) -> ItemKey {
    match item.kind {
        ItemKind::Line => ItemKey::Line(item.line),
        ItemKind::Style => ItemKey::Style(item.key.clone()),
        ItemKind::Info => ItemKey::Info(item.key.clone()),
        ItemKind::Attachment => ItemKey::Attachment(
            kind_tag(item.attachment_kind.unwrap_or(AttachmentKind::Font)),
            item.key.clone(),
        ),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct NowState {
    applied: bool,
    matches_after: bool,
}

struct Snapshot<'a> {
    document: &'a SubtitleDocument,
    order: OnceCell<Vec<LineId>>,
    styles: OnceCell<BTreeMap<Vec<u8>, Vec<Vec<u8>>>>,
    info: OnceCell<BTreeMap<Vec<u8>, Vec<u8>>>,
    attachments: OnceCell<AttachmentMap>,
}

impl<'a> Snapshot<'a> {
    fn new(document: &'a SubtitleDocument) -> Self {
        Self {
            document,
            order: OnceCell::new(),
            styles: OnceCell::new(),
            info: OnceCell::new(),
            attachments: OnceCell::new(),
        }
    }

    fn next_of(&self, id: LineId) -> Option<LineId> {
        let row = self.document.row(id)?;
        let order = self
            .order
            .get_or_init(|| self.document.lines().map(|l| l.id).collect());
        order.get(row + 1).copied()
    }

    fn styles(&self) -> &BTreeMap<Vec<u8>, Vec<Vec<u8>>> {
        self.styles.get_or_init(|| styles_of(self.document))
    }

    fn info(&self) -> &BTreeMap<Vec<u8>, Vec<u8>> {
        self.info.get_or_init(|| info_of(self.document))
    }

    fn attachments(&self) -> &AttachmentMap {
        self.attachments
            .get_or_init(|| attachments_of(self.document))
    }

    fn of(&self, item: &ReviewItem) -> NowState {
        match item.kind {
            ItemKind::Line => {
                let line = self.document.line(item.line);
                if item.before.is_none() {
                    return NowState {
                        applied: line.is_some(),
                        matches_after: line.is_some_and(|l| {
                            item.after
                                .as_ref()
                                .is_some_and(|after| same_line_fields(l, after))
                        }),
                    };
                }
                if item.after.is_none() {
                    return NowState {
                        applied: line.is_none(),
                        matches_after: line.is_none(),
                    };
                }
                let Some(line) = line else {
                    return NowState::default();
                };
                let fields_back = item
                    .before
                    .as_ref()
                    .is_some_and(|before| same_line_fields(line, before));
                let place_back = !item.moved || self.next_of(item.line) == item.before_next;
                let matches_after = item
                    .after
                    .as_ref()
                    .is_some_and(|after| same_line_fields(line, after));
                NowState {
                    applied: !fields_back || !place_back,
                    matches_after,
                }
            }
            ItemKind::Style => {
                let now = self.styles().get(&item.key).cloned();
                NowState {
                    applied: now != item.style_before,
                    matches_after: now == item.style_after,
                }
            }
            ItemKind::Info => {
                let now = self.info().get(&item.key).cloned();
                NowState {
                    applied: now != item.info_before,
                    matches_after: now == item.info_after,
                }
            }
            ItemKind::Attachment => {
                let kind = kind_tag(item.attachment_kind.unwrap_or(AttachmentKind::Font));
                let now = self.attachments().get(&(kind, item.key.clone())).cloned();
                NowState {
                    applied: now != item.attachment_before,
                    matches_after: now == item.attachment_after,
                }
            }
        }
    }
}

struct Live {
    change: usize,
    item: usize,
    edited_since: bool,
}

fn live_items(
    changes: &[&ReviewChange],
    session: &DocumentSession,
    mut pick: impl FnMut(&ReviewItem) -> bool,
) -> Vec<Live> {
    let mut out = Vec::new();
    let mut newest: HashMap<ItemKey, usize> = HashMap::new();
    let mut matches: Vec<bool> = Vec::new();
    let now = Snapshot::new(session.document());
    for (c, change) in changes.iter().enumerate() {
        if change.is_undone_in(session) {
            continue;
        }
        for (i, item) in change.items.iter().enumerate() {
            if !pick(item) {
                continue;
            }
            let state = now.of(item);
            if !state.applied {
                continue;
            }
            newest.insert(key_of(item), out.len());
            out.push(Live {
                change: c,
                item: i,
                edited_since: false,
            });
            matches.push(state.matches_after);
        }
    }
    for entry in &mut out {
        let key = key_of(&changes[entry.change].items[entry.item]);
        let last = newest[&key];
        entry.edited_since = !matches[last];
    }
    out
}

fn by_change_newest_first<'a>(
    changes: &'a [ReviewChange],
    picked: &[(usize, usize)],
) -> Vec<Vec<&'a ReviewItem>> {
    let mut out: Vec<Vec<&'a ReviewItem>> = Vec::new();
    let mut last: Option<usize> = None;
    for &(change_idx, item_idx) in picked.iter().rev() {
        if last != Some(change_idx) {
            out.push(Vec::new());
            last = Some(change_idx);
        }
        out.last_mut()
            .expect("group pushed above")
            .push(&changes[change_idx].items[item_idx]);
    }
    out
}

fn style_index(document: &SubtitleDocument, name: &[u8]) -> Option<usize> {
    decode_styles(document)
        .into_iter()
        .position(|s| s.name == name)
}

fn row_of(document: &SubtitleDocument, id: LineId) -> usize {
    document.row(id).map_or(0, |row| row + 1)
}

fn undo_items(doc: &mut SubtitleDocument, newest_first: &[Vec<&ReviewItem>]) -> bool {
    let mut renamed: BTreeMap<u64, LineId> = BTreeMap::new();
    let current = |renamed: &BTreeMap<u64, LineId>, id: LineId| -> LineId {
        renamed.get(&id.0).copied().unwrap_or(id)
    };
    let place = |doc: &SubtitleDocument,
                 renamed: &BTreeMap<u64, LineId>,
                 item: &ReviewItem|
     -> Option<LineId> {
        let before_next = item.before_next?;
        let next = current(renamed, before_next);
        doc.line(next).map(|_| next)
    };

    for items in newest_first {
        let mut placed: Vec<&ReviewItem> = Vec::new();
        for &item in items {
            match item.kind {
                ItemKind::Line => {
                    let id = current(&renamed, item.line);
                    if item.before.is_none() {
                        doc.remove_line(id);
                    } else if item.after.is_none() || item.moved {
                        placed.push(item);
                    }
                    if let (Some(before), Some(_)) = (&item.before, &item.after) {
                        let mut restored = before.clone();
                        restored.id = id;
                        if !doc.restore_line(SharedLine::new(restored)) {
                            return false;
                        }
                    }
                }
                ItemKind::Style => {
                    let at = style_index(doc, &item.key);
                    match &item.style_before {
                        None => {
                            if at.is_some() {
                                doc.remove_style(&item.key);
                            }
                        }
                        Some(fields) => {
                            if let Some(index) = at {
                                doc.edit_style(index, fields.clone());
                            } else {
                                doc.append_style(fields.clone());
                            }
                        }
                    }
                }
                ItemKind::Info => match &item.info_before {
                    Some(value) => {
                        doc.set_script_info(&item.key, value.clone());
                    }
                    None => {
                        doc.remove_script_info(&item.key);
                    }
                },
                ItemKind::Attachment => {
                    let kind = item.attachment_kind.unwrap_or(AttachmentKind::Font);
                    let listed = attachments(doc.parts());
                    for (idx, existing) in listed.iter().enumerate().rev() {
                        if existing.kind == kind && existing.name == item.key {
                            doc.remove_attachment(idx);
                        }
                    }
                    if let Some(before_bytes) = &item.attachment_before
                        && !doc.add_attachment(kind, &item.key, before_bytes)
                    {
                        return false;
                    }
                }
            }
        }
        placed.sort_by_key(|a| std::cmp::Reverse(a.before_row));
        for item in placed {
            let next = place(doc, &renamed, item);
            if item.after.is_some() {
                if !doc.move_line(current(&renamed, item.line), next) {
                    return false;
                }
                continue;
            }
            let Some(before) = &item.before else {
                return false;
            };
            let shared = SharedLine::new(before.clone());
            let inserted = match next {
                Some(before_id) => doc.insert_line_before(before_id, &shared),
                None => doc.append_line(&shared),
            };
            let Some(new_id) = inserted else {
                return false;
            };
            renamed.insert(item.line.0, new_id);
        }
    }
    true
}
