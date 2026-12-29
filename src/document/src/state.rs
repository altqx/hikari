use hikari_ass::lyrics_import::LyricsProblem;
use hikari_subtitle::{LineId, LockedLine, StepSelection};
use std::collections::BTreeSet;

/// Stable identifier of an open document within a workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentId(pub u64);

/// Process-unique identifier of one `DocumentSession` instance, scoping `LineId`-keyed caches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionSerial(pub u64);

/// Identity of one committed content state; distinct commits never share one, and Undo restores an earlier id.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId(pub u64);

/// Identifier of one authorized save write.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PermitId(pub u64);

/// Current line selection and active line within a document session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub active: Option<LineId>,
    pub selected: BTreeSet<LineId>,
    pub anchor: Option<LineId>,
    pub extent: Option<LineId>,
}

impl Selection {
    pub fn single(line: LineId) -> Self {
        let mut selected = BTreeSet::new();
        selected.insert(line);
        Self {
            active: Some(line),
            selected,
            anchor: Some(line),
            extent: None,
        }
    }

    pub fn to_step_selection(&self) -> StepSelection {
        StepSelection {
            active: self.active,
            selected: self.selected.iter().copied().collect(),
            anchor: self.anchor,
            extent: self.extent,
        }
    }

    pub fn from_step_selection(step: StepSelection) -> Self {
        Self {
            active: step.active,
            selected: step.selected.into_iter().collect(),
            anchor: step.anchor,
            extent: step.extent,
        }
    }
}

/// Edit marker state for one line relative to saves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChangeState {
    #[default]
    Unchanged,
    Modified,
    Saved,
}

/// Independent monotonic generation counters for diffing shared session state across panels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionGenerations {
    pub document: u64,
    pub draft: u64,
    pub selection: u64,
    pub save: u64,
    pub history: u64,
}

impl SessionGenerations {
    pub fn diff(&self, since: Self) -> SessionDiff {
        SessionDiff {
            document: self.document != since.document,
            draft: self.draft != since.draft,
            selection: self.selection != since.selection,
            save: self.save != since.save,
            history: self.history != since.history,
        }
    }
}

/// Which parts of a session changed between two `SessionGenerations` snapshots.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionDiff {
    pub document: bool,
    pub draft: bool,
    pub selection: bool,
    pub save: bool,
    pub history: bool,
}

impl SessionDiff {
    pub const fn any(&self) -> bool {
        self.document || self.draft || self.selection || self.save || self.history
    }
}

/// Shared cross-panel session state (selection, active line) with generation diffs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedSessionState {
    selection: Selection,
    generations: SessionGenerations,
}

impl SharedSessionState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn active_line(&self) -> Option<LineId> {
        self.selection.active
    }

    pub fn generations(&self) -> SessionGenerations {
        self.generations
    }

    pub fn diff_since(&self, since: SessionGenerations) -> SessionDiff {
        self.generations.diff(since)
    }

    /// Replaces the selection, bumping `generations.selection` only when it changed.
    pub fn set_selection(&mut self, selection: Selection) -> bool {
        if self.selection == selection {
            return false;
        }
        self.selection = selection;
        self.generations.selection += 1;
        true
    }

    /// Moves the active line without replacing the selected set, bumping `generations.selection` when it changed.
    pub fn set_active_line(&mut self, active: Option<LineId>) -> bool {
        if self.selection.active == active {
            return false;
        }
        self.selection.active = active;
        self.generations.selection += 1;
        true
    }

    pub(crate) fn bump_document(&mut self) {
        self.generations.document += 1;
    }

    pub(crate) fn bump_draft(&mut self) {
        self.generations.draft += 1;
    }

    pub(crate) fn bump_save(&mut self) {
        self.generations.save += 1;
    }

    pub(crate) fn bump_history(&mut self) {
        self.generations.history += 1;
    }
}

/// Phase of a background document load.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoadPhase {
    #[default]
    Idle,
    Reading,
    Parsing,
    Done,
    Cancelled,
    Failed,
}

/// Lock-free progress snapshot for a background document load.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadProgress {
    pub phase: LoadPhase,
    pub bytes_processed: u64,
    pub total_bytes: u64,
}

impl LoadProgress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            match self.phase {
                LoadPhase::Done => 1.0,
                _ => 0.0,
            }
        } else {
            (self.bytes_processed.min(self.total_bytes) as f64 / self.total_bytes as f64) as f32
        }
    }
}

/// Typed failure of a document open or reload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    NotFound,
    AccessDenied,
    Io(String),
    Cancelled,
    InvalidFormat,
    TooLarge { max_bytes: u64 },
    MalformedLyrics(Box<LyricsProblem>),
    ImportFailed(Box<str>),
    UnknownDocument,
    StaleTarget,
}

/// Terminal outcome of an atomic file write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    Written,
    Failed,
    Cancelled,
    DurabilityUncertain,
}

impl WriteOutcome {
    pub const fn published(self) -> bool {
        matches!(self, Self::Written | Self::DurabilityUncertain)
    }
}

/// Why a save request was refused before writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveRefusal {
    UnknownDocument,
    NoDestination,
    InvalidDraft,
}

/// Typed failure of an atomic save or autosave write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    Io(String),
}

/// Last save attempt for an open document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveStatus {
    pub permit: PermitId,
    pub outcome: Option<WriteOutcome>,
}

/// Outcome of one background autosave write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutosaveStatus {
    Written { generation: u64 },
    SkippedUnchanged,
    Failed(String),
}

/// Result delivered when a background autosave finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutosaveResult {
    pub key: String,
    pub status: AutosaveStatus,
}

/// Events emitted by a document session for thin GPUI `Entity` adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Lines an edit left as they were, because their file format locks them.
    LinesLocked { lines: Vec<LockedLine> },
    /// An edit was refused because it would leave lines outside their line group.
    GroupBreakRefused {
        /// The description line of the group, when the lines are in one now.
        description: Option<LineId>,
    },
}
