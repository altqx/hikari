use crate::line::SharedLine;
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

/// What a file format holds that a Document can't show, for the crate that reads and writes that format.
pub trait NativeFormat: Any + Send + Sync {
    fn extension(&self) -> &'static str;

    /// `None` when the format can't hold `parts` as they are now.
    fn copy_of(&self, parts: &DocumentParts<SharedLine>) -> Option<NativeCopy>;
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
