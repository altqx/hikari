use crate::document::Document;
use crate::line::{LineId, SharedLine};
use crate::parts::DocumentParts;
use std::any::Any;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

/// A Document written in its own format, for an autosave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeCopy {
    pub bytes: Vec<u8>,
    /// Files the bytes name that aren't on disk yet, by their path beside the document.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Why a row can't be edited in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockReason {
    Included,
    Karaoke,
    KaraokePart,
    Generated,
}

/// A Line that an edit may not change here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockedLine {
    pub line: LineId,
    pub lock: LockReason,
}

/// Where a save or a copy of a Document belongs, for the relative paths it writes.
#[derive(Debug, Clone, Copy)]
pub struct SavePlace<'a> {
    pub file: &'a Path,
    /// The `[Aegisub Project Garbage]` keys whose paths already start from `file`'s folder.
    pub placed_media: &'a [Vec<u8>],
}

impl Default for SavePlace<'_> {
    fn default() -> Self {
        Self {
            file: Path::new(""),
            placed_media: &[],
        }
    }
}

/// What a file format holds that a Document can't show, for the crate that reads and writes that format.
pub trait NativeFormat: Any + Send + Sync {
    fn extension(&self) -> &'static str;

    /// `None` when the format can't hold `parts` as they are now.
    fn copy_of(
        &self,
        parts: &DocumentParts<SharedLine>,
        place: SavePlace<'_>,
    ) -> Option<NativeCopy>;

    /// Whether nothing in the Document can change, because the format couldn't write it again.
    fn is_read_only(&self) -> bool {
        false
    }

    fn lock_of(&self, line: LineId) -> Option<LockReason>;

    /// Whether [`take_edits`](Self::take_edits) can write an edit of `line`, which has a lock, into what it shows.
    fn takes_edits(&self, _line: LineId) -> bool {
        false
    }

    /// Writes the edits of the touched Lines that show something else of the file into it, and shows them again.
    /// Those it can't hold stay as they are, for [`locked_changes`](Self::locked_changes) to find.
    fn take_edits(&self, _document: &mut Document<SharedLine>) {}

    /// Makes `kanji`, a Line of its own, the kanji line of the karaoke Line `karaoke`.
    fn join_kanji(
        &self,
        _document: &mut Document<SharedLine>,
        _karaoke: LineId,
        _kanji: LineId,
    ) -> bool {
        false
    }

    /// For each `\k` tag of `kanji`, the kanji line of a karaoke block, how many `\k` tags of the karaoke Line it spans.
    fn kanji_tag_spans(&self, _kanji: LineId) -> Vec<usize> {
        Vec::new()
    }

    /// The locked Lines that `after`, an edited copy of `before`, changed, removed or moved.
    fn locked_changes(
        &self,
        before: &Document<SharedLine>,
        after: &Document<SharedLine>,
    ) -> Vec<LockedLine>;

    /// Brings what the format holds beside the Lines in line with `after`, an edited copy of `before`: nothing names
    /// a Line that is gone, and a [copy](Document::mark_copy) has what its original has. `false` refuses the edit.
    fn follow(&self, _before: &Document<SharedLine>, _after: &mut Document<SharedLine>) -> bool {
        true
    }
}

/// The [`NativeFormat`] of a Document. Every clone and undo step of the Document shares it.
#[derive(Clone)]
pub struct NativeSource(Arc<dyn NativeFormat>);

impl NativeSource {
    pub fn new<T: NativeFormat>(source: T) -> Self {
        Self(Arc::new(source))
    }

    pub fn get<T: NativeFormat>(&self) -> Option<&T> {
        let source: &dyn Any = &*self.0;
        source.downcast_ref()
    }

    pub fn format(&self) -> &dyn NativeFormat {
        &*self.0
    }

    /// Whether both come from the same reading of a file.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for NativeSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NativeSource")
    }
}
