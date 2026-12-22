use std::sync::{Arc, Condvar, Mutex, PoisonError};

/// Bytes on their way between a plugin and its programs that the other side hasn't taken yet.
#[derive(Debug)]
pub(crate) struct Backlog {
    limit: usize,
    bytes: Mutex<usize>,
    taken: Condvar,
}

/// Some of a [`Backlog`]; dropping it makes room for more.
#[derive(Debug)]
pub struct Waiting {
    backlog: Arc<Backlog>,
    bytes: usize,
}

impl Backlog {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            limit,
            bytes: Mutex::new(0),
            taken: Condvar::new(),
        })
    }

    /// Blocks until `bytes` more fit. More than the limit fits only into an empty backlog.
    pub(crate) fn add(self: &Arc<Self>, bytes: usize) -> Waiting {
        let held = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut held = self
            .taken
            .wait_while(held, |held| !self.fits(*held, bytes))
            .unwrap_or_else(PoisonError::into_inner);
        *held += bytes;
        self.waiting(bytes)
    }

    pub(crate) fn try_add(self: &Arc<Self>, bytes: usize) -> Option<Waiting> {
        let mut held = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        self.fits(*held, bytes).then(|| {
            *held += bytes;
            self.waiting(bytes)
        })
    }

    fn fits(&self, held: usize, bytes: usize) -> bool {
        held == 0 || held + bytes <= self.limit
    }

    fn waiting(self: &Arc<Self>, bytes: usize) -> Waiting {
        Waiting {
            backlog: Arc::clone(self),
            bytes,
        }
    }
}

impl Waiting {
    pub(crate) fn join(&mut self, mut other: Self) {
        self.bytes += std::mem::take(&mut other.bytes);
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let backlog = &self.backlog;
        *backlog.bytes.lock().unwrap_or_else(PoisonError::into_inner) -= self.bytes;
        backlog.taken.notify_all();
    }
}
