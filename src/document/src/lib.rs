#![forbid(unsafe_code)]

mod atomic;
mod attachments;
mod autosave;
pub mod document_files;
mod draft;
mod groups;
mod loader;
mod reload_selection;
mod save_queue;
mod session;
mod state;
mod store;
pub mod text_import;
mod write_coordinator;

pub use atomic::{
    MAX_SUBTITLE_LOAD_BYTES, READ_CHUNK_BYTES, SaveTarget, atomic_write, atomic_write_unless,
    read_file_cancellable, read_file_cancellable_bounded,
};
pub use attachments::{
    AttachmentFile, AttachmentRow, AttachmentWarning, AttachmentWindowModel, ExtractOutcome,
    LARGE_ATTACHMENT_BYTES, LARGE_TOTAL_BYTES, MAX_ATTACHMENT_BYTES, attach_files,
    attach_loaded_files, attachment_file_path, attachment_rows, attachment_warnings,
    attachment_warnings_for_files, can_attach, extract_attachment, load_attachment_files,
    remove_attachments, safe_attachment_name,
};
pub use autosave::{
    AutosaveRequest, RecoveryBundle, RecoveryContent, RecoveryEntry, RecoveryStore,
    start_background_autosave,
};
pub use draft::{
    DraftChange, DraftProblem, DraftTexts, InvalidCommitPolicy, MARGIN_MAX, same_line_fields,
};
pub use groups::{
    group_breaks, group_contents, group_depth, group_members, group_memberships, group_owners,
};
pub use loader::{
    BackgroundLoadOptions, ImportHookFn, LoadCompletion, LoadHandle, LyricsDecodeFn, ReloadTarget,
    StagedOpen, WakeFn, load_ass_file_sync, load_subtitle_file_sync, parse_subtitle_file,
    start_background_load, start_background_load_with_options,
};
pub use save_queue::{EndedSave, LeftBehind, RunFn, SaveJob, SaveQueue, SaveTicket};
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
pub use store::{
    ACTIVE_LINE_KEY, DocumentStore, LAYOUT_KEY, SaveCompletion, SavePlan, document_with_save_extras,
};
pub use text_import::{add_text_lines, text_import_file};
pub use write_coordinator::{
    DestinationKey, FilePort, PermitRefusal, WriteCoordinator, WriteRefusal, WriteResult,
};

pub use hikari_ass::{Loaded, SaveOptions};
pub use hikari_subtitle::AttachmentKind;
pub use hikari_subtitle::{
    Document, DocumentParts, DocumentTime, History, Line, LineId, LinesTouched, NativeSource,
    SharedLine, StepSelection, SubtitleFormat,
};
