use std::io;
use std::path::{Path, PathBuf};

use crate::mux::{MkvToolNixVersion, TrackType};

/// Why a mux operation didn't happen. `reason` and `said` hold the system's or the tool's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxError {
    ToolMissing,
    /// The MKVToolNix that was found can't do what was asked.
    ToolTooOld {
        found: MkvToolNixVersion,
        needed: MkvToolNixVersion,
    },
    ToolNotStarted {
        tool: String,
        reason: String,
    },
    ToolFailed {
        tool: String,
        said: String,
    },
    ToolTimedOut {
        tool: String,
    },
    NoVideo,
    NoOutput,
    OutputReplacesInput,
    OutputExists {
        file: PathBuf,
    },
    NotEnoughSpace {
        needed: u64,
        free: u64,
    },
    HssForbidden {
        file: PathBuf,
    },
    /// MKVToolNix can't take this file as an input.
    UnsupportedSource {
        file: PathBuf,
    },
    Unreadable {
        file: PathBuf,
        reason: String,
    },
    NotWritable {
        file: PathBuf,
        reason: String,
    },
    UnknownNamePart {
        part: String,
    },
    UnknownTrackProperty {
        name: String,
    },
    SplittingUnsupported,
    BadChapters {
        reason: String,
    },
    BadRecipe {
        reason: String,
    },
    BadMtxcfg {
        reason: String,
    },
    UnsupportedMtxcfgVersion {
        version: u32,
    },
    BadQueueFile {
        reason: String,
    },
    BadArgument {
        argument: String,
    },
    MissingArgument {
        after: String,
    },
    Cancelled,
}

impl std::fmt::Display for MuxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for MuxError {}

pub(super) fn unreadable(file: &Path) -> impl Fn(io::Error) -> MuxError + '_ {
    move |e| MuxError::Unreadable {
        file: file.to_path_buf(),
        reason: e.to_string(),
    }
}

pub(super) fn not_writable(file: &Path) -> impl Fn(io::Error) -> MuxError + '_ {
    move |e| MuxError::NotWritable {
        file: file.to_path_buf(),
        reason: e.to_string(),
    }
}

/// One of the eight Matroska track flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackFlag {
    Default,
    Enabled,
    Forced,
    HearingImpaired,
    VisualImpaired,
    TextDescriptions,
    Original,
    Commentary,
}

/// One way the muxed file differs from the plan. Track and edition numbers count from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxMismatch {
    CouldNotCheck(MuxError),
    Title {
        expected: String,
        found: String,
    },
    TrackCount {
        expected: usize,
        found: usize,
    },
    Track {
        number: usize,
        what: TrackMismatch,
    },
    AttachmentMissing {
        name: String,
    },
    AttachmentDiffers {
        name: String,
    },
    AttachmentNotLeftOut {
        name: String,
    },
    EditionCount {
        expected: usize,
        found: usize,
    },
    Edition {
        number: usize,
    },
    /// The track looks different with only the file's own fonts.
    Fonts {
        number: usize,
    },
    InputHash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackMismatch {
    Type {
        expected: TrackType,
        found: TrackType,
    },
    Codec {
        expected: String,
        found: String,
    },
    Name {
        expected: String,
        found: String,
    },
    Language {
        expected: String,
        found: String,
    },
    Flag {
        flag: TrackFlag,
        expected: bool,
        found: bool,
    },
}
