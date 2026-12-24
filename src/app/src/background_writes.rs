use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::{Builder, JoinHandle};

type Job = Box<dyn FnOnce() + Send>;

static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static WRITERS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());
static AT_ONCE: AtomicBool = AtomicBool::new(false);

/// Writes a file off the UI thread. The app doesn't end before the write is over, see [`finish`].
pub(crate) fn write(job: impl FnOnce() + Send + 'static) {
    lock(&JOBS).push_back(Box::new(job));
    if AT_ONCE.load(Ordering::Relaxed) {
        finish();
        return;
    }
    if let Ok(writer) = Builder::new()
        .name("background-write".into())
        .spawn(run_jobs)
    {
        let mut writers = lock(&WRITERS);
        writers.retain(|writer| !writer.is_finished());
        writers.push(writer);
    }
}

/// Windows ends the process as soon as gpui's quit handlers return at a log-out, so `main` can't wait.
pub(crate) fn write_at_once() {
    AT_ONCE.store(true, Ordering::Relaxed);
    finish();
}

pub(crate) fn finish() {
    let writers = std::mem::take(&mut *lock(&WRITERS));
    for writer in writers {
        let _ = writer.join();
    }
    run_jobs();
}

fn run_jobs() {
    loop {
        let job = lock(&JOBS).pop_front();
        let Some(job) = job else {
            return;
        };
        job();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
