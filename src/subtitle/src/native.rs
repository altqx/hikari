use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// What a file format holds that a Document can't show, for the crate that reads and writes that format.
///
/// Every clone and undo step of the Document shares it.
#[derive(Clone)]
pub struct NativeSource(Arc<dyn Any + Send + Sync>);

impl NativeSource {
    pub fn new<T: Any + Send + Sync>(source: T) -> Self {
        Self(Arc::new(source))
    }

    pub fn get<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}

impl fmt::Debug for NativeSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NativeSource")
    }
}
