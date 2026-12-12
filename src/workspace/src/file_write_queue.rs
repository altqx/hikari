use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

pub type WriteFn = Box<dyn FnOnce() -> bool + Send>;
pub type DoneFn = Box<dyn FnOnce(bool) + Send>;

struct Queued {
    key: String,
    write: WriteFn,
    done: Option<DoneFn>,
}

struct Completed {
    done: DoneFn,
    written: bool,
}

struct Shared {
    queued: Vec<Queued>,
    completed: Vec<Completed>,
    busy: bool,
    stopping: bool,
    before_each_write: Option<Arc<dyn Fn() + Send + Sync>>,
    on_done_ready: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct Inner {
    state: Mutex<Shared>,
    wake: Condvar,
    settled: Condvar,
}

/// Runs file writes on one worker thread, one at a time, so disk I/O never blocks the caller's
/// thread. A newer write for the same key replaces any still-queued write for that key; the
/// currently running write finishes first. Destruction waits for every queued write.
pub struct FileWriteQueue {
    inner: Arc<Inner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for FileWriteQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl FileWriteQueue {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(Shared {
                    queued: Vec::new(),
                    completed: Vec::new(),
                    busy: false,
                    stopping: false,
                    before_each_write: None,
                    on_done_ready: None,
                }),
                wake: Condvar::new(),
                settled: Condvar::new(),
            }),
            worker: Mutex::new(None),
        }
    }

    /// Registers a wakeup callback invoked from the worker thread whenever a `done` callback is
    /// ready to be drained on the owner thread via [`Self::drain_done`].
    pub fn set_on_done_ready(&self, hook: impl Fn() + Send + Sync + 'static) {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.on_done_ready = Some(Arc::new(hook));
    }

    /// Sets an optional hook executed on the worker thread before each write (used by tests).
    pub fn set_before_each_write(&self, hook: impl Fn() + Send + Sync + 'static) {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.before_each_write = Some(Arc::new(hook));
    }

    /// Enqueues `write` under `key`; if a pending (not yet started) write exists for `key`, it is
    /// replaced along with its `done` callback.
    pub fn put(
        &self,
        key: impl Into<String>,
        write: impl FnOnce() -> bool + Send + 'static,
        done: Option<DoneFn>,
    ) {
        let key = key.into();
        let entry = Queued {
            key: key.clone(),
            write: Box::new(write),
            done,
        };
        {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.queued.iter_mut().find(|q| q.key == key) {
                *existing = entry;
            } else {
                guard.queued.push(entry);
            }
        }
        self.ensure_worker();
        self.inner.wake.notify_one();
    }

    /// Runs all completed `done` callbacks on the calling thread in completion order.
    pub fn drain_done(&self) -> usize {
        let pending = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut guard.completed)
        };
        let count = pending.len();
        for item in pending {
            (item.done)(item.written);
        }
        count
    }

    /// Waits for every queued and running write to finish, then drains all `done` callbacks on the
    /// calling thread.
    pub fn finish_writes(&self) {
        {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            while !guard.queued.is_empty() || guard.busy {
                guard = self
                    .inner
                    .settled
                    .wait(guard)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
        self.drain_done();
    }

    fn ensure_worker(&self) {
        let mut slot = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        let inner = Arc::clone(&self.inner);
        *slot = Some(thread::spawn(move || worker_loop(inner)));
    }
}

impl Drop for FileWriteQueue {
    fn drop(&mut self) {
        {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.stopping = true;
        }
        self.inner.wake.notify_all();
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

fn worker_loop(inner: Arc<Inner>) {
    let mut guard = inner.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        while !guard.stopping && guard.queued.is_empty() {
            guard = inner.wake.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        if guard.queued.is_empty() {
            return;
        }
        let next = guard.queued.remove(0);
        guard.busy = true;
        let hook = guard.before_each_write.clone();
        drop(guard);

        if let Some(hook) = hook {
            hook();
        }
        let written = (next.write)();

        guard = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let notify_ready = if let Some(done) = next.done {
            guard.completed.push(Completed { done, written });
            guard.on_done_ready.clone()
        } else {
            None
        };
        guard.busy = false;
        inner.settled.notify_all();
        if let Some(cb) = notify_ready {
            drop(guard);
            cb();
            guard = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        }
    }
}
