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
        files: Vec<PathBuf>,
    },
    /// A job of the queue writes the same output.
    OutputInQueue {
        file: PathBuf,
    },
    OutputBusy {
        file: PathBuf,
    },
    OutputIsSubtitles {
        file: PathBuf,
    },
    /// A file that was inside an untrusted folder leads out of it now.
    LeadsOutside {
        file: PathBuf,
    },
    QueueElsewhere,
    Crashed,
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
    /// Not one of mkvmerge's ways to split.
    BadSplit {
        split: String,
    },
    /// An option sends the tool's messages to a file, which would replace that file.
    MessagesRedirected,
    BadChapters {
        reason: String,
    },
    /// It is in an ordered edition.
    ChapterWithoutEnd {
        start_ns: u64,
    },
    BadRecipe {
        reason: String,
    },
    /// A file has no path from the folder of the choices that should name it.
    NotNameable {
        file: PathBuf,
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
    BadJobs {
        value: String,
        max: usize,
    },
    MissingArgument {
        after: String,
    },
    /// A link is in the place of a part. A split output is written only beside the name it was given.
    PartIsLink {
        file: PathBuf,
    },
    /// Files that had to give way and are still under another name.
    NotPutBack {
        files: Vec<PathBuf>,
        reason: String,
    },
    /// mkvmerge would put the parts' numbers at a `%d` in the name.
    NumberInName {
        file: PathBuf,
    },
    /// mkvmerge can't stretch files that are appended.
    StretchWithAppended,
    /// The video isn't what the plan was made for any more.
    VideoChanged {
        file: PathBuf,
    },
    /// A job in the queue reads or writes the video.
    VideoInQueue {
        file: PathBuf,
    },
    /// Another program, or the player, keeps the video from being replaced.
    VideoInUse {
        file: PathBuf,
    },
    Cancelled,
}

/// MKVToolNix looks for these before it reads anything else, so they count even as another
/// option's value.
const OPTIONS_THAT_REDIRECT_MESSAGES: [&str; 2] = ["-r", "--redirect-output"];

pub(super) fn refuse_redirected_messages(options: &[String]) -> Result<(), MuxError> {
    let redirects = |option: &String| OPTIONS_THAT_REDIRECT_MESSAGES.contains(&option.as_str());
    if options.iter().any(redirects) {
        return Err(MuxError::MessagesRedirected);
    }
    Ok(())
}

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
