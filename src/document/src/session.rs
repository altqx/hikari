use crate::document_files::{NewFileStyles, apply_new_file_styles};
use crate::draft::{
    DraftChange, DraftProblem, DraftTexts, InvalidCommitPolicy, apply, apply_owned, clamp_margins,
    merge, problem_of, problem_of_change, same_line_fields, unmark,
};
use crate::groups::{group_breaks, group_owners};
use crate::state::{
    AutosaveResult, ChangeState, ContentId, LoadEvent, LoadProgress, PlaybackCursor, SaveStatus,
    Selection, SessionDiff, SessionEvent, SessionGenerations, SessionSerial, SharedSessionState,
};
use hikari_ass::{Loaded, load_ass};
use hikari_subtitle::{
    Document, DocumentParts, DocumentTime, FxHashMap, History, Jump, Line, LineId, LinesTouched,
    LockReason, LockedLine, NativeSource, STEP_CAPACITY, SharedLine, same_line,
};
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A subtitle `Document` sharing every line payload through [`SharedLine`].
pub type SubtitleDocument = Document<SharedLine>;

/// Callback adjusting companion translation fields when committing a draft across multiple selected lines.
pub type Companion<'a> = &'a mut dyn FnMut(&Line, &mut Line);

/// Default ASS script used when creating an untitled document.
pub const DEFAULT_ASS_SCRIPT: &[u8] = concat!(
    "[Script Info]\r\n",
    "Title: HikariSub Ass File\r\n",
    "PlayResX: 1280\r\n",
    "PlayResY: 720\r\n",
    "ScaledBorderAndShadow: yes\r\n",
    "WrapStyle: 0\r\n",
    "ScriptType: v4.00+\r\n",
    "Last Style Storage: Default\r\n",
    "YCbCr Matrix: TV.601\r\n",
    "\r\n",
    "[V4+ Styles]\r\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, ",
    "Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, ",
    "MarginL, MarginR, MarginV, Encoding\r\n",
    "Style: Default,Garamond,40,&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1\r\n",
    "\r\n",
    "[Events]\r\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
    "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,\r\n",
)
.as_bytes();

const MAX_BUFFERED_EVENTS: usize = 256;

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// Why `DocumentSession::run` refused a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRefusal {
    StaleRevision,
    UnknownLine,
    Protected,
    Invalid,
    InvalidDraft,
    ReadOnly,
    GroupBreak,
    /// It would change Lines the file format locks; [`DocumentSession::last_locked_lines`] names them.
    LockedLines,
}

/// One history entry exposed to undo/redo UI and callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStep {
    pub name: Vec<u8>,
    pub active: Option<LineId>,
    pub active_row: usize,
    pub content: ContentId,
    pub touched: LinesTouched,
}

/// Immutable O(1)-cloned snapshot prepared for background or synchronous saving.
#[derive(Debug, Clone)]
pub struct SaveSnapshot {
    pub parts: DocumentParts<SharedLine>,
    pub content: ContentId,
    pub revision: u64,
    pub active: Option<LineId>,
}

/// A declared edit command applied to a working copy of the document.
pub struct Command<F> {
    pub name: Vec<u8>,
    pub expected_revision: u64,
    pub touches: BTreeSet<LineId>,
    pub keep_groups: bool,
    pub apply: F,
}

impl<F: FnOnce(&mut SubtitleDocument) -> bool> Command<F> {
    pub fn new(
        name: impl Into<Vec<u8>>,
        expected_revision: u64,
        touches: BTreeSet<LineId>,
        keep_groups: bool,
        apply: F,
    ) -> Self {
        Self {
            name: name.into(),
            expected_revision,
            touches,
            keep_groups,
            apply,
        }
    }
}

struct Draft {
    line: LineId,
    change: DraftChange,
    own: DraftChange,
}

struct Transaction {
    name: Vec<u8>,
    depth: usize,
    base_content: ContentId,
    base_selection: Selection,
}

/// Document editing session wrapping `hikari-subtitle`'s `History<SharedLine>`.
pub struct DocumentSession {
    serial: SessionSerial,
    history: History<SharedLine>,
    shared: SharedSessionState,
    revision: u64,
    version: u64,
    saved: Option<ContentId>,
    new_document: bool,
    read_only: bool,
    protected: bool,
    policy: InvalidCommitPolicy,
    draft: Option<Draft>,
    transaction: Option<Transaction>,
    next_change_version: u64,
    prepared_versions: FxHashMap<u64, Vec<u64>>,
    saved_versions: Arc<HashSet<u64>>,
    last_group_break: Vec<LineId>,
    group_break_count: usize,
    last_locked_lines: Vec<LockedLine>,
    told_locked: Vec<LockedLine>,
    events: VecDeque<SessionEvent>,
}

impl DocumentSession {
    pub const HISTORY_CAPACITY: usize = STEP_CAPACITY;

    /// Starts a session from `document`, initially marked saved at step 0.
    pub fn new(document: SubtitleDocument, protected_reference: bool) -> Self {
        let history = History::new(document, b"Open".to_vec());
        let saved = Some(ContentId(history.current().content));
        Self {
            serial: SessionSerial(NEXT_SERIAL.fetch_add(1, Ordering::Relaxed)),
            history,
            shared: SharedSessionState::new(),
            revision: 0,
            version: 0,
            saved,
            new_document: false,
            read_only: false,
            protected: protected_reference,
            policy: InvalidCommitPolicy::Block,
            draft: None,
            transaction: None,
            next_change_version: 1,
            prepared_versions: FxHashMap::default(),
            saved_versions: Arc::default(),
            last_group_break: Vec::new(),
            group_break_count: 0,
            last_locked_lines: Vec::new(),
            told_locked: Vec::new(),
            events: VecDeque::new(),
        }
    }

    pub fn from_loaded(loaded: Loaded) -> Self {
        Self::new(Document::new(loaded.document), false)
    }

    /// Creates an untitled ASS session with the default Script Info, style and one empty line, starting saved.
    pub fn new_empty_ass() -> Self {
        Self::new_ass(None)
    }

    /// [`Self::new_empty_ass`] with `styles` in place of the default style.
    pub fn new_ass(styles: Option<&NewFileStyles>) -> Self {
        let mut document = Document::new(load_ass(DEFAULT_ASS_SCRIPT).document);
        if let Some(styles) = styles.filter(|styles| !styles.styles.is_empty()) {
            apply_new_file_styles(&mut document, styles);
        }
        let mut session = Self::new(document, false);
        session.new_document = true;
        let first = session.document().lines().next().map(|line| line.id);
        if let Some(first) = first {
            session.set_selection(Selection::single(first));
        }
        session
    }

    /// A read-only session without lines, for a tab whose file still loads.
    pub fn loading() -> Self {
        let document = load_ass(b"[Script Info]\n\n[Events]\n").document;
        let mut session = Self::new(Document::new(document), false);
        session.read_only = true;
        session
    }

    /// A read-only session holding this document, revision and selection, without the history.
    pub fn read_only_copy(&self) -> Self {
        let mut copy = Self::new(self.document().clone(), self.protected);
        copy.revision = self.revision;
        copy.version = self.version;
        copy.read_only = true;
        copy.set_selection(self.selection().clone());
        copy
    }

    /// Holds `document` from now on, as its only step, for a session that shows another one's content.
    pub fn follow(&mut self, document: SubtitleDocument) {
        self.draft = None;
        self.history = History::new(document, b"Open".to_vec());
        self.saved = Some(self.content_id());
        self.revision += 1;
        self.version += 1;
        self.shared.bump_document();
        self.shared.bump_history();
    }

    pub fn with_history_budget(mut self, bytes: usize) -> Self {
        self.history = self.history.with_budget(bytes);
        self
    }

    pub fn document(&self) -> &SubtitleDocument {
        self.history.document()
    }

    pub fn parts(&self) -> &DocumentParts<SharedLine> {
        self.document().parts()
    }

    pub fn shared_state(&self) -> &SharedSessionState {
        &self.shared
    }

    pub fn selection(&self) -> &Selection {
        self.shared.selection()
    }

    pub fn playback(&self) -> PlaybackCursor {
        self.shared.playback()
    }

    pub fn generations(&self) -> SessionGenerations {
        self.shared.generations()
    }

    pub fn diff_since(&self, since: SessionGenerations) -> SessionDiff {
        self.shared.diff_since(since)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Advances the revision strictly past `previous`, e.g. when a tab is reloaded in place.
    pub fn advance_revision_past(&mut self, previous: u64) {
        self.revision = self.revision.max(previous.saturating_add(1));
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn serial(&self) -> SessionSerial {
        self.serial
    }

    pub fn content_id(&self) -> ContentId {
        ContentId(self.history.current().content)
    }

    /// Whether the Document still has a step made after the content `after`, up to `last`.
    pub fn builds_on(&self, after: ContentId, last: ContentId) -> bool {
        self.history.builds_on(after.0, last.0)
    }

    pub fn saved_content_id(&self) -> Option<ContentId> {
        self.saved
    }

    pub fn is_new_document(&self) -> bool {
        self.new_document
    }

    pub fn mark_new_document(&mut self) {
        self.new_document = true;
    }

    pub fn is_dirty(&self) -> bool {
        self.draft.is_some() || self.has_unsaved_steps()
    }

    /// [`is_dirty`](Self::is_dirty) without the line that is being edited.
    pub fn has_unsaved_steps(&self) -> bool {
        self.saved != Some(self.content_id())
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Whether edits are refused: by [`set_read_only`](Self::set_read_only), or because the file can't be written again.
    pub fn is_read_only(&self) -> bool {
        let native = self.document().parts().native.as_ref();
        self.read_only || native.is_some_and(|native| native.format().is_read_only())
    }

    /// Whether the session itself is locked read-only (ignoring native-format read-only flags).
    pub fn is_session_read_only(&self) -> bool {
        self.read_only
    }

    pub fn set_protected(&mut self, protected: bool) {
        self.protected = protected;
    }

    pub fn is_protected(&self) -> bool {
        self.protected
    }

    pub fn set_invalid_commit_policy(&mut self, policy: InvalidCommitPolicy) {
        self.policy = policy;
    }

    pub fn invalid_commit_policy(&self) -> InvalidCommitPolicy {
        self.policy
    }

    pub fn set_selection(&mut self, selection: Selection) -> bool {
        if !self.shared.set_selection(selection) {
            return false;
        }
        self.told_locked.clear();
        let active = self.shared.active_line();
        let generation = self.shared.generations().selection;
        self.push_event(SessionEvent::SelectionChanged { active, generation });
        true
    }

    /// Moves the active line, committing a pending draft on another line first.
    pub fn navigate_to(&mut self, line: LineId) -> bool {
        if let Some(ref draft) = self.draft
            && draft.line != line
        {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            self.commit_inner(true, b"Edit Line".to_vec(), None);
        }
        if self.shared.set_active_line(Some(line)) {
            let generation = self.shared.generations().selection;
            self.push_event(SessionEvent::SelectionChanged {
                active: Some(line),
                generation,
            });
        }
        true
    }

    /// Selects `selection`, writing the pending edit of the line that is left. False, with nothing
    /// changed, when that edit is invalid and stays pending.
    pub fn move_selection(&mut self, selection: Selection) -> bool {
        if let Some(line) = selection.active
            && self.selection().active != Some(line)
            && !self.navigate_to(line)
        {
            return false;
        }
        self.set_selection(selection);
        true
    }

    pub fn set_playback(&mut self, cursor: PlaybackCursor) -> bool {
        if !self.shared.set_playback(cursor) {
            return false;
        }
        let generation = self.shared.generations().playback;
        self.push_event(SessionEvent::PlaybackChanged { cursor, generation });
        true
    }

    pub fn set_playback_position(&mut self, position: DocumentTime, frame: Option<i64>) -> bool {
        let mut cursor = self.shared.playback();
        cursor.position = position;
        cursor.frame = frame;
        self.set_playback(cursor)
    }

    pub fn set_playing(&mut self, playing: bool) -> bool {
        let mut cursor = self.shared.playback();
        cursor.playing = playing;
        self.set_playback(cursor)
    }

    pub fn edit_draft(&mut self, line: LineId, change: &DraftChange) -> bool {
        if self.protected || self.is_read_only() || self.document().line(line).is_none() {
            return false;
        }
        if self.refuse_locked_draft(line) {
            return false;
        }
        if let Some(ref draft) = self.draft
            && draft.line != line
        {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            self.commit_inner(true, b"Edit Line".to_vec(), None);
        }
        let was_dirty = self.is_dirty();
        let draft = self.draft.get_or_insert_with(|| Draft {
            line,
            change: DraftChange::default(),
            own: DraftChange::default(),
        });
        let before = draft.change.clone();
        merge(&mut draft.change, change);
        unmark(&mut draft.own, change, &before);
        self.draft_changed(line, was_dirty);
        true
    }

    pub fn edit_draft_text(&mut self, line: LineId, text: Vec<u8>) -> bool {
        if self.protected || self.is_read_only() || self.document().line(line).is_none() {
            return false;
        }
        if self.refuse_locked_draft(line) {
            return false;
        }
        if let Some(ref draft) = self.draft
            && draft.line != line
        {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            self.commit_inner(true, b"Edit Line".to_vec(), None);
        }
        let was_dirty = self.is_dirty();
        match self.draft {
            Some(ref mut draft) => {
                if draft.change.text.as_deref() != Some(text.as_slice()) {
                    draft.own.text = None;
                }
                draft.change.text = Some(text);
            }
            None => {
                self.draft = Some(Draft {
                    line,
                    change: DraftChange {
                        text: Some(text),
                        ..DraftChange::default()
                    },
                    own: DraftChange::default(),
                });
            }
        }
        self.draft_changed(line, was_dirty);
        true
    }

    fn draft_changed(&mut self, line: LineId, was_dirty: bool) {
        self.version += 1;
        let draft_gen = self.shared.bump_draft();
        self.push_event(SessionEvent::DraftChanged {
            line: Some(line),
            generation: draft_gen,
        });
        if self.shared.set_active_line(Some(line)) {
            let sel_gen = self.shared.generations().selection;
            self.push_event(SessionEvent::SelectionChanged {
                active: Some(line),
                generation: sel_gen,
            });
        }
        if !was_dirty {
            self.notify_save_state(None);
        }
    }

    pub fn draft_texts(&self) -> DraftTexts {
        self.draft
            .as_ref()
            .map(|draft| DraftTexts::of(&draft.change))
            .unwrap_or_default()
    }

    /// Puts back what [`draft_texts`](Self::draft_texts) gave for `line` earlier and keeps the draft's other fields.
    /// The draft goes when nothing in it differs from the line any more.
    pub fn restore_draft_texts(&mut self, line: LineId, texts: &DraftTexts) -> bool {
        let elsewhere = self.draft_line().is_some_and(|draft| draft != line);
        let Some(committed) = self.document().line(line).cloned() else {
            return false;
        };
        if self.protected || self.is_read_only() || elsewhere || self.refuse_locked_draft(line) {
            return false;
        }
        let was_dirty = self.is_dirty();
        let draft = self.draft.get_or_insert_with(|| Draft {
            line,
            change: DraftChange::default(),
            own: DraftChange::default(),
        });
        if draft.change.text != texts.text {
            draft.own.text = None;
        }
        if draft.change.translation != texts.translation {
            draft.own.translation = None;
        }
        draft.change.text = texts.text.clone();
        draft.change.translation = texts.translation.clone();
        draft.change.translation_carried = texts.translation_carried;
        draft.change.extra = texts.extra.clone();
        let mut record = (*committed).clone();
        apply(&mut record, &draft.change);
        if same_line_fields(&committed, &record) {
            self.discard_draft();
        } else {
            self.draft_changed(line, was_dirty);
        }
        true
    }

    pub fn draft_line(&self) -> Option<LineId> {
        self.draft.as_ref().map(|draft| draft.line)
    }

    pub fn draft_text(&self) -> Option<&[u8]> {
        let draft = self.draft.as_ref()?;
        if let Some(ref text) = draft.change.text {
            return Some(text.as_slice());
        }
        self.document()
            .line(draft.line)
            .map(|line| line.text.as_slice())
    }

    pub fn draft_record(&self) -> Option<Line> {
        let draft = self.draft.as_ref()?;
        let line = self.document().line(draft.line)?;
        let mut record = (**line).clone();
        apply(&mut record, &draft.change);
        Some(record)
    }

    pub fn draft_change(&self) -> Option<(LineId, &DraftChange)> {
        self.draft.as_ref().map(|draft| (draft.line, &draft.change))
    }

    pub fn draft_own_fields(&self) -> Option<&DraftChange> {
        self.draft.as_ref().map(|draft| &draft.own)
    }

    pub fn draft_problem(&self) -> Option<DraftProblem> {
        let draft = self.draft.as_ref()?;
        let line = self.document().line(draft.line)?;
        problem_of_change(line, &draft.change)
    }

    pub fn keep_draft_fields_to_its_line(&mut self, fields: &DraftChange) {
        if let Some(ref mut draft) = self.draft {
            merge(&mut draft.own, fields);
            self.version += 1;
            let generation = self.shared.bump_draft();
            let line = Some(draft.line);
            self.push_event(SessionEvent::DraftChanged { line, generation });
        }
    }

    pub fn discard_draft(&mut self) {
        if self.draft.is_none() {
            return;
        }
        let was_dirty = self.is_dirty();
        self.draft = None;
        self.version += 1;
        let generation = self.shared.bump_draft();
        self.push_event(SessionEvent::DraftChanged {
            line: None,
            generation,
        });
        if was_dirty != self.is_dirty() {
            self.notify_save_state(None);
        }
    }

    pub fn commit_draft(&mut self) -> bool {
        self.commit_inner(false, b"Edit Line".to_vec(), None)
    }

    pub fn commit_draft_as(&mut self, name: impl Into<Vec<u8>>) -> bool {
        self.commit_inner(false, name.into(), None)
    }

    /// Commits the pending draft to its own line and every selected line in one step.
    pub fn commit_draft_to_selected(
        &mut self,
        name: impl Into<Vec<u8>>,
        leaving: bool,
        mut companion: Option<Companion<'_>>,
        amending: Option<ContentId>,
    ) -> bool {
        let name = name.into();
        if self.draft.is_none() {
            return false;
        }
        let mut selected = self.edited_together();
        if selected.len() < 2 {
            return self.commit_inner(leaving, name, amending);
        }
        let Some(mut record) = self.draft_record() else {
            self.discard_draft();
            return false;
        };
        if problem_of(&record).is_some() {
            if self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            clamp_margins(&mut record);
        }
        let was_dirty = self.is_dirty();
        let draft = self.draft.take().expect("draft checked above");
        self.version += 1;
        let draft_gen = self.shared.bump_draft();
        self.push_event(SessionEvent::DraftChanged {
            line: None,
            generation: draft_gen,
        });

        selected.insert(draft.line);
        let mut next = self.history.document_to_edit();
        let mut changed = false;
        let mut locked = Vec::new();
        for id in selected {
            let Some(existing) = self.document().line(id) else {
                continue;
            };
            if let Some(lock) = self.edit_lock(id) {
                locked.push(LockedLine { line: id, lock });
                continue;
            }
            let mut updated = (**existing).clone();
            let other = id != draft.line;
            if draft.change.text.is_some() && !(other && draft.own.text.is_some()) {
                updated.text = record.text.clone();
            }
            if draft.change.translation.is_some()
                && !(other && (draft.own.translation.is_some() || draft.change.translation_carried))
            {
                updated.set_translation(record.translation().to_vec());
            }
            if draft.change.start.is_some() && !(other && draft.own.start.is_some()) {
                updated.start.value = record.start.value;
            }
            if draft.change.end.is_some() && !(other && draft.own.end.is_some()) {
                updated.end.value = record.end.value;
            }
            if draft.change.margin_left.is_some() && !(other && draft.own.margin_left.is_some()) {
                updated.margin_left.value = record.margin_left.value;
            }
            if draft.change.margin_right.is_some() && !(other && draft.own.margin_right.is_some()) {
                updated.margin_right.value = record.margin_right.value;
            }
            if draft.change.margin_vertical.is_some()
                && !(other && draft.own.margin_vertical.is_some())
            {
                updated.margin_vertical.value = record.margin_vertical.value;
            }
            if draft.change.comment.is_some() && !(other && draft.own.comment.is_some()) {
                updated.comment = record.comment;
            }
            if draft.change.layer.is_some() && !(other && draft.own.layer.is_some()) {
                updated.layer.value = record.layer.value;
            }
            if draft.change.style.is_some() && !(other && draft.own.style.is_some()) {
                updated.style = record.style.clone();
            }
            if draft.change.actor.is_some() && !(other && draft.own.actor.is_some()) {
                updated.actor = record.actor.clone();
            }
            if draft.change.effect.is_some() && !(other && draft.own.effect.is_some()) {
                updated.effect = record.effect.clone();
            }
            if draft.change.start_frame.is_some() && !(other && draft.own.start_frame.is_some()) {
                updated.set_start_frame(record.start_frame());
            }
            if draft.change.end_frame.is_some() && !(other && draft.own.end_frame.is_some()) {
                updated.set_end_frame(record.end_frame());
            }
            if draft.change.extra.is_some() && !other {
                updated.set_extra(record.extra().to_vec());
            }
            if other {
                (draft.change.details.without(&draft.own.details)).apply(&mut updated.details);
            } else {
                draft.change.details.apply(&mut updated.details);
            }
            if other
                && let Some(ref mut cb) = companion
                && (draft.change.translation_carried
                    || (draft.change.translation.is_none()
                        && (draft.change.text.is_some() || draft.change.style.is_some())))
            {
                cb(existing, &mut updated);
            }
            if leaving
                && !other
                && self.policy == InvalidCommitPolicy::Legacy
                && updated.end.value < updated.start.value
            {
                updated.end.value = updated.start.value;
            }
            if same_line_fields(existing, &updated) {
                continue;
            }
            changed = true;
            updated.edited = true;
            updated.change_version = self.take_change_version();
            next.replace_line(SharedLine::new(updated));
        }
        let unheld = self.settle_native(&mut next);
        if !unheld.is_empty() {
            changed = self.put_back(&unheld, &mut next);
            locked.extend(unheld);
        }
        if !locked.is_empty() {
            self.leave_locked(locked);
        }
        changed = changed && self.follow_native(&mut next);
        if !changed {
            if was_dirty != self.is_dirty() {
                self.notify_save_state(None);
            }
            return false;
        }
        self.push_state(next, name, amending, was_dirty);
        true
    }

    /// Runs `command` and marks every line it adds or edits as changed.
    pub fn run<F>(&mut self, command: Command<F>) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        self.run_command(command, true, false)
    }

    /// Runs `command`; its lines have the change versions the command gives them.
    pub fn run_keeping_marks<F>(&mut self, command: Command<F>) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        self.run_command(command, false, false)
    }

    /// As [`run`](Self::run), for an edit of each Line on its own: Lines the file format locks stay as they are, and
    /// only an edit of nothing else is refused.
    pub fn run_on_unlocked<F>(&mut self, command: Command<F>) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        self.run_command(command, true, true)
    }

    /// As [`run_on_unlocked`](Self::run_on_unlocked), with the change marks of [`run_keeping_marks`](Self::run_keeping_marks).
    pub fn run_on_unlocked_keeping_marks<F>(
        &mut self,
        command: Command<F>,
    ) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        self.run_command(command, false, true)
    }

    fn mark_changed_lines(&mut self, working: &mut SubtitleDocument) {
        let before = self.document();
        let unmarked: Vec<SharedLine> = working
            .touched()
            .iter()
            .filter_map(|&id| {
                let now = working.line(id)?;
                let missing = before.line(id).is_none_or(|old| {
                    old.change_version == now.change_version && !same_line(old, now)
                });
                missing.then(|| now.clone())
            })
            .collect();
        if unmarked.is_empty() {
            return;
        }
        let version = self.take_change_version();
        for mut line in unmarked {
            line.make_mut().change_version = version;
            line.refresh_meta();
            working.restore_line(line);
        }
    }

    fn run_command<F>(
        &mut self,
        command: Command<F>,
        mark: bool,
        leave_locked: bool,
    ) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        self.run_command_inner(command, mark, leave_locked, false)
    }

    /// Runs a command that edits the native source directly, honoring session read-only locks even when the native format is read-only.
    pub fn run_native_source_edit<F>(&mut self, command: Command<F>) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        self.run_command_inner(command, true, false, true)
    }

    fn run_command_inner<F>(
        &mut self,
        command: Command<F>,
        mark: bool,
        leave_locked: bool,
        allow_native_read_only: bool,
    ) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        if self.protected {
            return Err(CommandRefusal::Protected);
        }
        if if allow_native_read_only {
            self.read_only
        } else {
            self.is_read_only()
        } {
            return Err(CommandRefusal::ReadOnly);
        }
        if let Some(ref draft) = self.draft
            && command.touches.contains(&draft.line)
        {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return Err(CommandRefusal::InvalidDraft);
            }
            self.commit_draft();
        }
        if command.expected_revision != self.revision {
            return Err(CommandRefusal::StaleRevision);
        }
        if !command
            .touches
            .iter()
            .all(|&id| self.document().line(id).is_some())
        {
            return Err(CommandRefusal::UnknownLine);
        }
        let mut working = self.history.document_to_edit();
        if !(command.apply)(&mut working) {
            return Err(CommandRefusal::Invalid);
        }
        if command.keep_groups {
            let broken = group_breaks(self.document(), &working);
            self.last_group_break = broken;
            if !self.last_group_break.is_empty() {
                self.group_break_count += 1;
                let owners = group_owners(self.document());
                let description = self
                    .last_group_break
                    .iter()
                    .find_map(|id| owners.get(id).copied().flatten());
                self.push_event(SessionEvent::GroupBreakRefused { description });
                return Err(CommandRefusal::GroupBreak);
            }
        }
        let locked = self.settle_native(&mut working);
        if !locked.is_empty() {
            let left = leave_locked && self.put_back(&locked, &mut working);
            if !left {
                self.refuse_locked(locked);
                return Err(CommandRefusal::LockedLines);
            }
            self.leave_locked(locked);
        }
        let joined_by_command = working.joins().len();
        if !self.follow_native(&mut working) {
            return Err(CommandRefusal::Invalid);
        }
        let joined = working.joins()[joined_by_command..].to_vec();
        if mark {
            self.mark_changed_lines(&mut working);
        }
        let was_dirty = self.is_dirty();
        self.push_state(working, command.name, None, was_dirty);
        self.select_joined(&joined);
        Ok(())
    }

    /// Selects the kept Line where one that was joined to it was selected.
    fn select_joined(&mut self, joined: &[(LineId, LineId)]) {
        if joined.is_empty() {
            return;
        }
        let mut selection = self.selection().clone();
        for &(gone, kept) in joined {
            if selection.selected.remove(&gone) {
                selection.selected.insert(kept);
            }
            let ends = [
                &mut selection.active,
                &mut selection.anchor,
                &mut selection.extent,
            ];
            for end in ends {
                if *end == Some(gone) {
                    *end = Some(kept);
                }
            }
        }
        self.set_selection(selection);
    }

    /// Lets the file format write the edits of `working` into what its Lines show, and gives those it can't hold.
    fn settle_native(&self, working: &mut SubtitleDocument) -> Vec<LockedLine> {
        if let Some(native) = working.parts().native.clone() {
            native.format().take_edits(working);
        }
        let native = self.document().parts().native.as_ref();
        native.map_or_else(Vec::new, |native| {
            native.format().locked_changes(self.document(), working)
        })
    }

    /// Brings what the file format holds beside the Lines in line with the edits of `working`. `false` refuses them.
    fn follow_native(&self, working: &mut SubtitleDocument) -> bool {
        let native = working.parts().native.clone();
        native.is_none_or(|native| native.format().follow(self.document(), working))
    }

    /// Undoes what `working` changed in the `locked` Lines. `false` when it changed no other Line, or removed or moved any.
    fn put_back(&self, locked: &[LockedLine], working: &mut SubtitleDocument) -> bool {
        let before = self.document();
        let changed_others = working.touched().len() > locked.len();
        if !changed_others || working.reordered() {
            return false;
        }
        locked.iter().all(|locked| {
            working.line(locked.line).is_some()
                && before
                    .line(locked.line)
                    .is_some_and(|line| working.restore_line(line.clone()))
        })
    }

    fn refuse_locked(&mut self, lines: Vec<LockedLine>) {
        self.last_locked_lines.clone_from(&lines);
        self.push_event(SessionEvent::LinesLocked { lines });
    }

    /// As [`refuse_locked`](Self::refuse_locked), but told once for a selection: typing and dialogs repeat their edits.
    fn leave_locked(&mut self, lines: Vec<LockedLine>) {
        if self.told_locked != lines {
            self.told_locked.clone_from(&lines);
            self.refuse_locked(lines);
        }
    }

    /// Why the file format doesn't let `line` be edited here.
    pub fn line_lock(&self, line: LineId) -> Option<LockReason> {
        let native = self.document().parts().native.as_ref()?;
        native.format().lock_of(line)
    }

    /// [`line_lock`](Self::line_lock), but `None` when an edit of `line` goes into what the Line shows of the file.
    pub fn edit_lock(&self, line: LineId) -> Option<LockReason> {
        let native = self.document().parts().native.as_ref()?;
        let lock = native.format().lock_of(line)?;
        (!native.format().takes_edits(line)).then_some(lock)
    }

    /// The selected Lines that an edit of the active one also changes. A karaoke block counts as one of its Lines, the
    /// active or else the first: what its other Lines show isn't what is edited.
    pub fn edited_together(&self) -> BTreeSet<LineId> {
        let Selection {
            active, selected, ..
        } = self.selection();
        let is_part = |line: LineId| self.line_lock(line) == Some(LockReason::KaraokePart);
        let mut together = selected.clone();
        if selected.len() < 2 || !selected.iter().any(|&line| is_part(line)) {
            return together;
        }
        let mut of_block: Option<LineId> = None;
        for line in self.document().lines().map(|line| line.id) {
            if !is_part(line) {
                of_block = None;
            }
            if !selected.contains(&line) {
                continue;
            }
            match of_block {
                Some(first) if Some(line) == *active => {
                    together.remove(&first);
                    of_block = Some(line);
                }
                Some(_) => {
                    together.remove(&line);
                }
                None => of_block = Some(line),
            }
        }
        together
    }

    fn refuse_locked_draft(&mut self, line: LineId) -> bool {
        let Some(lock) = self.edit_lock(line) else {
            return false;
        };
        self.leave_locked(vec![LockedLine { line, lock }]);
        true
    }

    /// The Lines the last [`CommandRefusal::LockedLines`] was about.
    pub fn last_locked_lines(&self) -> &[LockedLine] {
        &self.last_locked_lines
    }

    pub fn last_group_break(&self) -> &[LineId] {
        &self.last_group_break
    }

    pub fn group_break_count(&self) -> usize {
        self.group_break_count
    }

    /// Starts a grouped edit transaction; nested calls share the outermost transaction and fold into one undo step.
    pub fn begin_transaction(&mut self, name: impl Into<Vec<u8>>) -> bool {
        if self.protected || self.is_read_only() {
            return false;
        }
        if let Some(ref mut tx) = self.transaction {
            tx.depth += 1;
            return true;
        }
        if self.draft.is_some() {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            self.commit_draft();
        }
        self.transaction = Some(Transaction {
            name: name.into(),
            depth: 1,
            base_content: self.content_id(),
            base_selection: self.shared.selection().clone(),
        });
        true
    }

    /// Ends the current transaction, folding all steps recorded inside the outermost transaction into one named step.
    pub fn commit_transaction(&mut self) -> bool {
        let Some(ref mut tx) = self.transaction else {
            return false;
        };
        if tx.depth > 1 {
            tx.depth -= 1;
            return true;
        }
        if self.draft.is_some() {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            self.commit_draft();
        }
        let tx = self.transaction.take().expect("transaction checked above");
        let last = self.content_id();
        if last != tx.base_content {
            self.fold_steps(tx.base_content, last, tx.name);
        }
        true
    }

    /// Aborts the active transaction, restoring the pre-transaction document and selection with no redo leftovers.
    pub fn rollback_transaction(&mut self) -> bool {
        let Some(tx) = self.transaction.take() else {
            return false;
        };
        self.discard_draft();
        let Some(base_index) = self.history.index_of(tx.base_content.0) else {
            return false;
        };
        let moved = matches!(self.history.go_to(base_index), Jump::Moved(_));
        self.history.truncate_to_cursor();
        self.set_selection(tx.base_selection);
        if moved {
            self.revision += 1;
            self.version += 1;
            let doc_gen = self.shared.bump_document();
            self.shared.bump_history();
            self.push_event(SessionEvent::DocumentChanged {
                revision: self.revision,
                content_id: self.content_id(),
                generation: doc_gen,
            });
            self.notify_save_state(None);
        }
        true
    }

    pub fn in_transaction(&self) -> bool {
        self.transaction.is_some()
    }

    pub fn transaction_depth(&self) -> usize {
        self.transaction.as_ref().map_or(0, |tx| tx.depth)
    }

    pub fn can_undo(&self) -> bool {
        self.history.cursor() > 0 || self.draft.is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.history.cursor() + 1 < self.history.len()
    }

    pub fn undo(&mut self) -> bool {
        if self.protected || self.is_read_only() {
            return false;
        }
        if self.draft.is_some()
            && self.draft_problem().is_some()
            && self.policy == InvalidCommitPolicy::Block
        {
            return false;
        }
        self.commit_draft();
        let Some(selection) = self.history.undo() else {
            return false;
        };
        self.apply_jump(Jump::Moved(selection))
    }

    pub fn redo(&mut self) -> bool {
        if self.protected || self.is_read_only() || self.draft.is_some() || !self.can_redo() {
            return false;
        }
        let Some(selection) = self.history.redo() else {
            return false;
        };
        self.apply_jump(Jump::Moved(selection))
    }

    pub fn go_to(&mut self, step: usize) -> bool {
        if self.protected || self.is_read_only() {
            return false;
        }
        if self.draft.is_some() {
            if self.draft_problem().is_some() && self.policy == InvalidCommitPolicy::Block {
                return false;
            }
            self.commit_draft();
        }
        let jump = self.history.go_to(step);
        self.apply_jump(jump)
    }

    pub fn fold_steps(
        &mut self,
        base: ContentId,
        last: ContentId,
        name: impl Into<Vec<u8>>,
    ) -> bool {
        let folded = self.history.fold_steps(base.0, last.0, name.into());
        if folded {
            self.version += 1;
            self.shared.bump_history();
        }
        folded
    }

    pub fn history_size(&self) -> usize {
        self.history.len()
    }

    pub fn history_cursor(&self) -> usize {
        self.history.cursor()
    }

    pub fn dropped_steps(&self) -> usize {
        self.history.dropped_steps()
    }

    pub fn history_bytes(&self) -> usize {
        self.history.history_bytes()
    }

    pub fn step_name(&self, step: usize) -> Option<&[u8]> {
        self.history.step(step).map(|s| s.name.as_slice())
    }

    pub fn step_info(&self, step: usize) -> Option<HistoryStep> {
        let s = self.history.step(step)?;
        Some(HistoryStep {
            name: s.name.clone(),
            active: s.selection.active,
            active_row: s.active_row,
            content: ContentId(s.content),
            touched: s.touched,
        })
    }

    pub fn history_steps(&self) -> Vec<HistoryStep> {
        self.history
            .steps()
            .map(|s| HistoryStep {
                name: s.name.clone(),
                active: s.selection.active,
                active_row: s.active_row,
                content: ContentId(s.content),
                touched: s.touched,
            })
            .collect()
    }

    pub fn step_document(&self, step: usize) -> Option<&SubtitleDocument> {
        self.history.step(step).map(|s| &s.document)
    }

    pub fn saved_step(&self) -> Option<usize> {
        self.saved.and_then(|id| self.history.index_of(id.0))
    }

    /// Commits any pending draft and captures an O(1) `DocumentParts` snapshot for saving.
    pub fn prepare_save(&mut self) -> Result<SaveSnapshot, DraftProblem> {
        if let Some(problem) = self.draft_problem()
            && self.policy == InvalidCommitPolicy::Block
        {
            return Err(problem);
        }
        self.commit_draft();
        let content = self.content_id();
        if self.next_change_version > 1 {
            let versions: Vec<u64> = self
                .history
                .document()
                .lines()
                .filter_map(|line| (line.change_version != 0).then_some(line.change_version))
                .collect();
            self.prepared_versions.insert(content.0, versions);
        }
        Ok(SaveSnapshot {
            parts: self.document().parts().clone(),
            content,
            revision: self.revision,
            active: self.shared.active_line(),
        })
    }

    pub fn mark_saved(&mut self, content: ContentId) {
        self.saved = Some(content);
        if let Some(versions) = self.prepared_versions.remove(&content.0) {
            self.add_saved_versions(versions);
        } else if let Some(step) = self.history.index_of(content.0)
            && let Some(step) = self.history.step(step)
        {
            let versions = step
                .document
                .lines()
                .map(|line| line.change_version)
                .filter(|&version| version != 0)
                .collect();
            self.add_saved_versions(versions);
        }
        self.notify_save_state(None);
    }

    fn add_saved_versions(&mut self, mut versions: Vec<u64>) {
        versions.retain(|version| !self.saved_versions.contains(version));
        if !versions.is_empty() {
            Arc::make_mut(&mut self.saved_versions).extend(versions);
        }
    }

    /// The change versions of Lines that a save has written. It is another `Arc` only after a save that adds to them.
    pub fn saved_versions(&self) -> &Arc<HashSet<u64>> {
        &self.saved_versions
    }

    pub fn mark_unsaved(&mut self) {
        self.saved = None;
        self.notify_save_state(None);
    }

    pub fn change_state(&self, line: &Line) -> ChangeState {
        if line.change_version == 0 {
            ChangeState::Unchanged
        } else if self.saved_versions.contains(&line.change_version) {
            ChangeState::Saved
        } else {
            ChangeState::Modified
        }
    }

    /// Allocates a fresh change version for commands that mark edited lines.
    pub fn next_change_version(&mut self) -> u64 {
        self.take_change_version()
    }

    /// Changes the file format behind the Document, in every undo step too.
    pub fn set_native(&mut self, native: Option<&NativeSource>) {
        for document in self.history.documents_mut() {
            document.set_native(native.cloned());
        }
        self.version += 1;
        let doc_gen = self.shared.bump_document();
        self.push_event(SessionEvent::DocumentChanged {
            revision: self.revision,
            content_id: self.content_id(),
            generation: doc_gen,
        });
    }

    /// Changes what the file format keeps beside the Document, in every undo step too. `change` gives `None` to keep it.
    pub fn amend_native(&mut self, change: impl Fn(&NativeSource) -> Option<NativeSource>) -> bool {
        let mut last: Option<(NativeSource, Option<NativeSource>)> = None;
        let mut is_changed = false;
        for document in self.history.documents_mut() {
            let Some(native) = document.parts().native.clone() else {
                continue;
            };
            let amended = match last.take() {
                Some((before, after)) if before.is_same(&native) => after,
                _ => change(&native),
            };
            if let Some(after) = &amended {
                document.set_native(Some(after.clone()));
                is_changed = true;
            }
            last = Some((native, amended));
        }
        if is_changed {
            self.version += 1;
            let doc_gen = self.shared.bump_document();
            self.push_event(SessionEvent::DocumentChanged {
                revision: self.revision,
                content_id: self.content_id(),
                generation: doc_gen,
            });
        }
        is_changed
    }

    /// Takes the file format away from the Document in every undo step, after `amend` changed the Document of each.
    pub fn leave_native(&mut self, mut amend: impl FnMut(&mut SubtitleDocument)) {
        self.history.amend_documents(|document| {
            amend(document);
            document.set_native(None);
        });
        self.revision += 1;
        self.version += 1;
        let doc_gen = self.shared.bump_document();
        self.push_event(SessionEvent::DocumentChanged {
            revision: self.revision,
            content_id: self.content_id(),
            generation: doc_gen,
        });
    }

    /// Changes every undo step's Document in place, without adding a step or changing the unsaved mark.
    pub fn amend_documents(
        &mut self,
        mut amend: impl FnMut(&mut SubtitleDocument) -> bool,
    ) -> bool {
        let mut is_changed = false;
        self.history.amend_documents(|document| {
            if amend(document) {
                is_changed = true;
            }
        });
        if !is_changed {
            return false;
        }
        let mut selection = self.selection().clone();
        let kept = |id: &LineId| self.document().line(*id).is_some();
        selection.selected.retain(kept);
        selection.active = selection
            .active
            .filter(kept)
            .or_else(|| selection.selected.iter().next().copied())
            .or_else(|| self.document().lines().next().map(|line| line.id));
        if let Some(active) = selection.active {
            selection.selected.insert(active);
        }
        selection.anchor = selection.anchor.filter(kept).or(selection.active);
        selection.extent = selection.extent.filter(kept);
        self.set_selection(selection);
        if self
            .draft
            .as_ref()
            .is_some_and(|draft| self.document().line(draft.line).is_none())
        {
            self.discard_draft();
        }
        self.revision += 1;
        self.version += 1;
        let doc_gen = self.shared.bump_document();
        self.push_event(SessionEvent::DocumentChanged {
            revision: self.revision,
            content_id: self.content_id(),
            generation: doc_gen,
        });
        true
    }

    pub fn amend_script_info(&mut self, key: &[u8], value: Vec<u8>) -> bool {
        let changed = self.history.document_mut().set_script_info(key, value);
        if changed {
            self.version += 1;
            let doc_gen = self.shared.bump_document();
            self.push_event(SessionEvent::DocumentChanged {
                revision: self.revision,
                content_id: self.content_id(),
                generation: doc_gen,
            });
        }
        changed
    }

    pub fn amend_hikari_property(&mut self, key: &[u8], value: Vec<u8>) -> bool {
        let changed = self.history.document_mut().set_hikari_property(key, value);
        if changed {
            self.version += 1;
            let doc_gen = self.shared.bump_document();
            self.push_event(SessionEvent::DocumentChanged {
                revision: self.revision,
                content_id: self.content_id(),
                generation: doc_gen,
            });
        }
        changed
    }

    pub fn amend_project_garbage(&mut self, key: &[u8], value: Vec<u8>) -> bool {
        let changed = self.history.document_mut().set_project_garbage(key, value);
        if changed {
            self.version += 1;
            let doc_gen = self.shared.bump_document();
            self.push_event(SessionEvent::DocumentChanged {
                revision: self.revision,
                content_id: self.content_id(),
                generation: doc_gen,
            });
        }
        changed
    }

    /// Records a background load progress snapshot and bumps `generations.load`.
    pub fn record_load_progress(&mut self, progress: LoadProgress) {
        let generation = self.shared.bump_load();
        self.push_event(SessionEvent::LoadProgress {
            progress,
            generation,
        });
    }

    /// Records a terminal background load event and bumps `generations.load`.
    pub fn record_load_finished(&mut self, event: LoadEvent) {
        let generation = self.shared.bump_load();
        self.push_event(SessionEvent::LoadFinished { event, generation });
    }

    /// Records a background autosave completion and bumps `generations.save`.
    pub fn record_autosave_result(&mut self, result: AutosaveResult) {
        let generation = self.shared.bump_save();
        self.push_event(SessionEvent::AutosaveCompleted { result, generation });
    }

    /// Records a save status update and bumps `generations.save`.
    pub fn record_save_status(&mut self, status: SaveStatus) {
        self.notify_save_state(Some(status));
    }

    /// Drains buffered events emitted since the last drain.
    pub fn drain_events(&mut self) -> Vec<SessionEvent> {
        self.events.drain(..).collect()
    }

    fn take_change_version(&mut self) -> u64 {
        let version = self.next_change_version;
        self.next_change_version += 1;
        version
    }

    fn commit_inner(&mut self, leaving: bool, name: Vec<u8>, amending: Option<ContentId>) -> bool {
        let Some(ref draft) = self.draft else {
            return false;
        };
        let id = draft.line;
        let Some(current) = self.document().line(id) else {
            self.discard_draft();
            return false;
        };
        let has_problem = problem_of_change(current, &draft.change).is_some();
        if has_problem && self.policy == InvalidCommitPolicy::Block {
            return false;
        }
        let was_dirty = self.is_dirty();
        let taken = self.draft.take().expect("draft checked above");
        self.version += 1;
        let draft_gen = self.shared.bump_draft();
        self.push_event(SessionEvent::DraftChanged {
            line: None,
            generation: draft_gen,
        });

        let Some(current) = self.document().line(id) else {
            if was_dirty != self.is_dirty() {
                self.notify_save_state(None);
            }
            return false;
        };
        let mut record = (**current).clone();
        apply_owned(&mut record, taken.change);
        if has_problem {
            clamp_margins(&mut record);
            if leaving && record.end.value < record.start.value {
                record.end.value = record.start.value;
            }
        }
        if same_line_fields(current, &record) {
            if was_dirty != self.is_dirty() {
                self.notify_save_state(None);
            }
            return false;
        }
        record.edited = true;
        record.change_version = self.take_change_version();
        let mut next = self.history.document_to_edit();
        next.replace_line(SharedLine::new(record));
        let locked = self.settle_native(&mut next);
        if !locked.is_empty() {
            self.refuse_locked(locked);
            return false;
        }
        if !self.follow_native(&mut next) {
            return false;
        }
        self.push_state(next, name, amending, was_dirty);
        true
    }

    fn push_state(
        &mut self,
        document: SubtitleDocument,
        name: Vec<u8>,
        amending: Option<ContentId>,
        was_dirty: bool,
    ) {
        let selection = self.shared.selection().to_step_selection();
        self.history
            .push(document, name, selection, amending.map(|c| c.0));
        self.revision += 1;
        self.version += 1;
        let doc_gen = self.shared.bump_document();
        self.shared.bump_history();
        self.push_event(SessionEvent::DocumentChanged {
            revision: self.revision,
            content_id: self.content_id(),
            generation: doc_gen,
        });
        if was_dirty != self.is_dirty() {
            self.notify_save_state(None);
        }
    }

    fn without_gone_lines(&self, mut selection: Selection) -> Selection {
        let document = self.document();
        let is_here = |line: &LineId| document.line(*line).is_some();
        selection.selected.retain(is_here);
        Selection {
            active: selection.active.filter(is_here),
            selected: selection.selected,
            anchor: selection.anchor.filter(is_here),
            extent: selection.extent.filter(is_here),
        }
    }

    fn apply_jump(&mut self, jump: Jump) -> bool {
        match jump {
            Jump::Refused => false,
            Jump::Stayed => {
                self.version += 1;
                true
            }
            Jump::Moved(selection) => {
                let was_dirty = self.is_dirty();
                self.version += 1;
                self.revision += 1;
                let doc_gen = self.shared.bump_document();
                self.shared.bump_history();
                self.push_event(SessionEvent::DocumentChanged {
                    revision: self.revision,
                    content_id: self.content_id(),
                    generation: doc_gen,
                });
                let selection = Selection::from_step_selection(selection);
                let shown = self.without_gone_lines(selection);
                self.set_selection(shown);
                if was_dirty != self.is_dirty() {
                    self.notify_save_state(None);
                }
                true
            }
        }
    }

    fn notify_save_state(&mut self, status: Option<SaveStatus>) {
        let generation = self.shared.bump_save();
        self.push_event(SessionEvent::SaveStateChanged {
            dirty: self.is_dirty(),
            saved_content: self.saved,
            status,
            generation,
        });
    }

    fn push_event(&mut self, event: SessionEvent) {
        if self.events.len() == MAX_BUFFERED_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }
}
