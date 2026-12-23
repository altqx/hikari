use crate::document::Document;
use crate::line::{LineId, SharedLine};
use crate::parts::DocumentParts;
use std::any::Any;
use std::fmt;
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

/// What a file format holds that a Document can't show, for the crate that reads and writes that format.
pub trait NativeFormat: Any + Send + Sync {
    fn extension(&self) -> &'static str;

    /// `None` when the format can't hold `parts` as they are now.
    fn copy_of(&self, parts: &DocumentParts<SharedLine>) -> Option<NativeCopy>;

    fn lock_of(&self, line: LineId) -> Option<LockReason>;

    /// The locked Lines that `after`, an edited copy of `before`, changed, removed or moved.
    fn locked_changes(
        &self,
        before: &Document<SharedLine>,
        after: &Document<SharedLine>,
    ) -> Vec<LockedLine>;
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
}

impl fmt::Debug for NativeSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NativeSource")
    }
}
