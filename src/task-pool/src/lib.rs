#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

type Task = Box<dyn FnOnce() + Send + 'static>;

fn catch_panic(body: impl FnOnce()) {
    let _ = panic::catch_unwind(AssertUnwindSafe(body));
}

/// Default worker count: one fewer than available hardware threads, at least one.
pub fn default_workers() -> usize {
    thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(1)
}

struct QueueState {
    tasks: VecDeque<Task>,
    in_flight: usize,
    stopping: bool,
}

struct Shared {
    state: Mutex<QueueState>,
    wake: Condvar,
    idle: Condvar,
}

struct InFlightGuard<'a>(&'a Shared);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight -= 1;
        if state.in_flight == 0 && state.tasks.is_empty() {
            self.0.idle.notify_all();
        }
    }
}

fn worker_main(shared: Arc<Shared>) {
    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(task) = state.tasks.pop_front() {
            state.in_flight += 1;
            drop(state);
            {
                let _in_flight = InFlightGuard(&shared);
                catch_panic(task);
            }
            state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            continue;
        }
        if state.stopping {
            break;
        }
        state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
    }
}

/// A fixed-width worker thread pool.
pub struct TaskPool {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl TaskPool {
    /// Creates a pool with `workers` threads, or [`default_workers`] when `workers == 0`.
    pub fn new(workers: usize) -> Self {
        let count = if workers == 0 {
            default_workers()
        } else {
            workers
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(QueueState {
                tasks: VecDeque::new(),
                in_flight: 0,
                stopping: false,
            }),
            wake: Condvar::new(),
            idle: Condvar::new(),
        });
        let mut threads = Vec::with_capacity(count);
        for index in 0..count {
            let shared_worker = Arc::clone(&shared);
            if let Ok(handle) = thread::Builder::new()
                .name(format!("hikari-pool-{index}"))
                .spawn(move || worker_main(shared_worker))
            {
                threads.push(handle);
            }
        }
        Self { shared, threads }
    }

    /// Queues `f` to run on a worker thread. Panics inside `f` are caught so the worker stays alive.
    pub fn submit<F>(&self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        if self.threads.is_empty() {
            catch_panic(f);
            return;
        }
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopping {
            drop(state);
            catch_panic(|| drop(f));
            return;
        }
        state.tasks.push_back(Box::new(f));
        drop(state);
        self.shared.wake.notify_one();
    }

    /// Blocks until every queued and running `submit` task has finished.
    pub fn wait_idle(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        while !state.tasks.is_empty() || state.in_flight > 0 {
            state = self
                .shared
                .idle
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for TaskPool {
    fn drop(&mut self) {
        let unstarted = {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.stopping = true;
            let tasks = std::mem::take(&mut state.tasks);
            if state.in_flight == 0 {
                self.shared.idle.notify_all();
            }
            tasks
        };
        self.shared.wake.notify_all();
        for task in unstarted {
            catch_panic(|| drop(task));
        }
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Barrier, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn submit_runs_all_tasks_and_wait_idle_waits() {
        let pool = TaskPool::new(4);
        let done = Arc::new(AtomicUsize::new(0));
        for _ in 0..200 {
            let done = Arc::clone(&done);
            pool.submit(move || {
                done.fetch_add(1, Ordering::Relaxed);
            });
        }
        pool.wait_idle();
        assert_eq!(done.load(Ordering::Acquire), 200);
    }

    #[test]
    fn submit_runs_in_parallel_across_workers() {
        let pool = TaskPool::new(2);
        let barrier = Arc::new(Barrier::new(2));
        let done = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let barrier = Arc::clone(&barrier);
            let done = Arc::clone(&done);
            pool.submit(move || {
                barrier.wait();
                done.fetch_add(1, Ordering::Relaxed);
            });
        }
        pool.wait_idle();
        assert_eq!(done.load(Ordering::Acquire), 2);
    }

    #[test]
    fn panicking_task_is_caught_and_pool_keeps_working() {
        let pool = TaskPool::new(1);
        for round in 0..4 {
            pool.submit(move || panic!("boom {round}"));
        }
        let ran = Arc::new(AtomicUsize::new(0));
        let ran_submit = Arc::clone(&ran);
        pool.submit(move || {
            ran_submit.fetch_add(1, Ordering::Relaxed);
        });
        pool.wait_idle();
        assert_eq!(ran.load(Ordering::Acquire), 1);
    }

    #[test]
    fn worker_survives_panicking_submit_task() {
        let pool = TaskPool::new(1);
        let after = Arc::new(AtomicBool::new(false));
        pool.submit(|| panic!("intentional worker panic"));
        let after_run = Arc::clone(&after);
        pool.submit(move || {
            after_run.store(true, Ordering::Release);
        });
        pool.wait_idle();
        assert!(after.load(Ordering::Acquire));
    }

    #[test]
    fn drop_cleans_up_unstarted_tasks_and_joins_workers() {
        struct DropCounter(Arc<AtomicUsize>);
        impl Drop for DropCounter {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let dropped = Arc::new(AtomicUsize::new(0));
        let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let started = Arc::new(AtomicBool::new(false));

        let pool = TaskPool::new(1);
        let release_worker = Arc::clone(&release);
        let started_worker = Arc::clone(&started);
        let c0 = DropCounter(Arc::clone(&dropped));
        pool.submit(move || {
            let _keep = c0;
            started_worker.store(true, Ordering::Release);
            let (lock, cv) = &*release_worker;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
        });
        let deadline = Instant::now() + Duration::from_millis(500);
        while !started.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "worker never started first task");
            std::thread::yield_now();
        }
        for _ in 0..10 {
            let c = DropCounter(Arc::clone(&dropped));
            pool.submit(move || {
                let _keep = c;
            });
        }
        let release_thread = Arc::clone(&release);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let (lock, cv) = &*release_thread;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        });
        drop(pool);
        releaser.join().unwrap();
        assert_eq!(dropped.load(Ordering::Acquire), 11);
    }
}
