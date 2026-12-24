use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;

type Job = Box<dyn FnOnce() + Send>;

struct Queue {
    waiting: VecDeque<Job>,
    running: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    waiting: VecDeque::new(),
    running: 0,
});
static JOB_ENDED: Condvar = Condvar::new();
static AT_ONCE: AtomicBool = AtomicBool::new(false);

/// Writes a file off the UI thread. The app doesn't end before the write is over, see [`finish`].
pub(crate) fn write(job: impl FnOnce() + Send + 'static) {
    lock().waiting.push_back(Box::new(job));
    if AT_ONCE.load(Ordering::Relaxed) {
        finish();
        return;
    }
    let _ = Builder::new()
        .name("background-write".into())
        .spawn(run_jobs);
}

/// Windows ends the process as soon as gpui's quit handlers return at a log-out, so `main` can't wait.
pub(crate) fn write_at_once() {
    AT_ONCE.store(true, Ordering::Relaxed);
    finish();
}

/// Returns once every write is over, also those that another thread runs. A job can't call this.
pub(crate) fn finish() {
    run_jobs();
    let mut queue = lock();
    while queue.running > 0 {
        queue = JOB_ENDED
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        lock().running -= 1;
        JOB_ENDED.notify_all();
    }
}

fn run_jobs() {
    loop {
        let job = {
            let mut queue = lock();
            let Some(job) = queue.waiting.pop_front() else {
                return;
            };
            queue.running += 1;
            job
        };
        let _running = Running;
        job();
    }
}

fn lock() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}
