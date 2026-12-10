#![forbid(unsafe_code)]

mod draft;
mod groups;
mod session;
mod state;

pub use draft::{DraftChange, DraftProblem, InvalidCommitPolicy, MARGIN_MAX, same_line_fields};
pub use groups::{
    group_breaks, group_contents, group_depth, group_members, group_memberships, group_owners,
};
pub use session::{
    Command, CommandRefusal, Companion, DEFAULT_ASS_SCRIPT, DocumentSession, HistoryStep,
    SaveSnapshot, SubtitleDocument,
};
pub use state::{
    AutosaveResult, AutosaveStatus, ChangeState, ContentId, DocumentId, LoadError, LoadEvent,
    LoadPhase, LoadProgress, PermitId, PlaybackCursor, SaveError, SaveRefusal, SaveStatus,
    Selection, SessionDiff, SessionEvent, SessionGenerations, SessionSerial, SharedSessionState,
    WriteOutcome,
};

pub use hikari_ass::{Loaded, SaveOptions};
pub use hikari_subtitle::{
    Document, DocumentParts, DocumentTime, History, Line, LineId, LinesTouched, StepSelection,
    SubtitleFormat,
};
