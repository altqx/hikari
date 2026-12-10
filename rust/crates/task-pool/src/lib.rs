#![forbid(unsafe_code)]

use hikari_bridge_guard::{Panicked, guard};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

type Task = Box<dyn FnOnce() + Send + 'static>;
type ParallelFn = Arc<dyn Fn(usize) + Send + Sync + 'static>;
type CancelFn = Arc<dyn Fn() -> bool + Send + Sync + 'static>;

/// Default worker count: one fewer than available hardware threads, at least one.
pub fn default_workers() -> usize {
    thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(1)
}

struct Batch {
    count: usize,
    next: AtomicUsize,
    active: AtomicUsize,
    aborted: AtomicBool,
    done_mutex: Mutex<()>,
    done_cv: Condvar,
    panic: Mutex<Option<Panicked>>,
    run: ParallelFn,
    cancelled: Option<CancelFn>,
}

impl Batch {
    fn record_panic(&self, panicked: Panicked) {
        self.aborted.store(true, Ordering::Relaxed);
        let mut slot = self.panic.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(panicked);
        }
    }

    fn is_stopped(&self) -> bool {
        if self.aborted.load(Ordering::Relaxed) {
            return true;
        }
        if let Some(ref cancelled) = self.cancelled {
            match guard(|| cancelled()) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(panicked) => {
                    self.record_panic(panicked);
                    return true;
                }
            }
        }
        false
    }

    fn has_more(&self) -> bool {
        !self.is_stopped() && self.next.load(Ordering::Relaxed) < self.count
    }

    fn drive(&self) {
        loop {
            if self.is_stopped() {
                break;
            }
            let index = self.next.fetch_add(1, Ordering::Relaxed);
            if index >= self.count {
                break;
            }
            if let Err(panicked) = guard(|| (self.run)(index)) {
                self.record_panic(panicked);
                break;
            }
        }
    }
}

struct ActiveGuard<'a>(&'a Batch);

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        if self.0.active.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _done = self.0.done_mutex.lock().unwrap_or_else(|e| e.into_inner());
            self.0.done_cv.notify_all();
        }
    }
}

struct QueueState {
    tasks: VecDeque<Task>,
    batches: Vec<Arc<Batch>>,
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

struct BatchGuard<'a> {
    shared: &'a Shared,
    batch: Arc<Batch>,
}

impl Drop for BatchGuard<'_> {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.batches.retain(|b| !Arc::ptr_eq(b, &self.batch));
        }
        if self.batch.active.load(Ordering::Acquire) != 0 {
            let mut done = self
                .batch
                .done_mutex
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            while self.batch.active.load(Ordering::Acquire) != 0 {
                done = self
                    .batch
                    .done_cv
                    .wait(done)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

fn worker_main(shared: Arc<Shared>) {
    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(batch) = state.batches.iter().find(|b| b.has_more()).cloned() {
            batch.active.fetch_add(1, Ordering::AcqRel);
            drop(state);
            {
                let _active = ActiveGuard(&batch);
                batch.drive();
            }
            state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            continue;
        }
        if let Some(task) = state.tasks.pop_front() {
            state.in_flight += 1;
            drop(state);
            {
                let _in_flight = InFlightGuard(&shared);
                let _ = guard(task);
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

/// A fixed-width worker thread pool with deadlock-free nested `parallel_for`.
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
                batches: Vec::new(),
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

    /// Number of worker threads owned by this pool.
    pub fn workers(&self) -> usize {
        self.threads.len()
    }

    /// Queues `f` to run on a worker thread. Panics inside `f` are caught so the worker stays alive.
    pub fn submit<F>(&self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        if self.threads.is_empty() {
            let _ = guard(f);
            return;
        }
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopping {
            drop(state);
            let _ = guard(|| drop(f));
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

    /// Runs `f(0..count)` across pool workers and the calling thread, blocking until all started items finish.
    pub fn parallel_for<F>(&self, count: usize, f: Arc<F>)
    where
        F: Fn(usize) + Send + Sync + 'static,
    {
        self.run_parallel(count, f, None);
    }

    /// Runs `f(0..count)` until `cancelled()` returns true, blocking until every in-flight item returns.
    pub fn parallel_for_until<F, C>(&self, count: usize, f: Arc<F>, cancelled: Arc<C>)
    where
        F: Fn(usize) + Send + Sync + 'static,
        C: Fn() -> bool + Send + Sync + 'static,
    {
        self.run_parallel(count, f, Some(cancelled));
    }

    fn run_parallel(&self, count: usize, run: ParallelFn, cancelled: Option<CancelFn>) {
        if count == 0 {
            return;
        }
        if count == 1 || self.threads.is_empty() {
            for index in 0..count {
                if let Some(ref is_cancelled) = cancelled {
                    match guard(|| is_cancelled()) {
                        Ok(true) => return,
                        Ok(false) => {}
                        Err(panicked) => panic!("{}", panicked.message),
                    }
                }
                if let Err(panicked) = guard(|| run(index)) {
                    panic!("{}", panicked.message);
                }
            }
            return;
        }
        let batch = Arc::new(Batch {
            count,
            next: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            aborted: AtomicBool::new(false),
            done_mutex: Mutex::new(()),
            done_cv: Condvar::new(),
            panic: Mutex::new(None),
            run,
            cancelled,
        });
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.stopping {
                state.batches.push(Arc::clone(&batch));
                let helpers = (count - 1).min(self.threads.len());
                drop(state);
                if helpers >= self.threads.len() {
                    self.shared.wake.notify_all();
                } else {
                    for _ in 0..helpers {
                        self.shared.wake.notify_one();
                    }
                }
            }
        }
        {
            let _batch_guard = BatchGuard {
                shared: &self.shared,
                batch: Arc::clone(&batch),
            };
            batch.drive();
        }
        let panic = batch.panic.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(panicked) = panic {
            panic!("{}", panicked.message);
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
            let _ = guard(|| drop(task));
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
    fn default_workers_is_at_least_one() {
        assert!(default_workers() >= 1);
    }

    #[test]
    fn new_uses_requested_or_default_worker_count() {
        let default_pool = TaskPool::new(0);
        assert_eq!(default_pool.workers(), default_workers());
        let fixed = TaskPool::new(3);
        assert_eq!(fixed.workers(), 3);
    }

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
    fn parallel_for_runs_every_index_once() {
        let pool = TaskPool::new(4);
        let hits: Arc<Vec<AtomicUsize>> = Arc::new((0..500).map(|_| AtomicUsize::new(0)).collect());
        let hits_run = Arc::clone(&hits);
        pool.parallel_for(
            hits.len(),
            Arc::new(move |i: usize| {
                hits_run[i].fetch_add(1, Ordering::Relaxed);
            }),
        );
        for (i, slot) in hits.iter().enumerate() {
            assert_eq!(slot.load(Ordering::Acquire), 1, "index {i}");
        }
    }

    #[test]
    fn parallel_for_handles_zero_and_one() {
        let pool = TaskPool::new(2);
        let ran = Arc::new(AtomicUsize::new(0));
        let ran_zero = Arc::clone(&ran);
        pool.parallel_for(
            0,
            Arc::new(move |_| {
                ran_zero.fetch_add(1, Ordering::Relaxed);
            }),
        );
        assert_eq!(ran.load(Ordering::Acquire), 0);
        let ran_one = Arc::clone(&ran);
        pool.parallel_for(
            1,
            Arc::new(move |i| {
                assert_eq!(i, 0);
                ran_one.fetch_add(1, Ordering::Relaxed);
            }),
        );
        assert_eq!(ran.load(Ordering::Acquire), 1);
    }

    #[test]
    fn nested_submit_calling_parallel_for_never_deadlocks_even_with_one_worker() {
        for workers in [1, 2, 4] {
            let pool = Arc::new(TaskPool::new(workers));
            let completed = Arc::new(AtomicUsize::new(0));
            for _ in 0..32 {
                let pool_inner = Arc::clone(&pool);
                let completed_inner = Arc::clone(&completed);
                pool.submit(move || {
                    let sum = Arc::new(AtomicUsize::new(0));
                    let sum_run = Arc::clone(&sum);
                    pool_inner.parallel_for(
                        64,
                        Arc::new(move |i| {
                            sum_run.fetch_add(i, Ordering::Relaxed);
                        }),
                    );
                    assert_eq!(sum.load(Ordering::Acquire), 64 * 63 / 2);
                    completed_inner.fetch_add(1, Ordering::Relaxed);
                });
            }
            pool.wait_idle();
            assert_eq!(completed.load(Ordering::Acquire), 32);
        }
    }

    #[test]
    fn stress_nested_parallel_for_and_cancel() {
        let pool = Arc::new(TaskPool::new(4));
        let deadline = Instant::now() + Duration::from_secs(10);
        for round in 0..40 {
            assert!(
                Instant::now() < deadline,
                "nested stress timed out on round {round}"
            );
            let finished = Arc::new(AtomicUsize::new(0));
            for job in 0..8 {
                let pool_job = Arc::clone(&pool);
                let finished_job = Arc::clone(&finished);
                pool.submit(move || {
                    let cancel = Arc::new(AtomicBool::new(false));
                    let active_after_return = Arc::new(AtomicBool::new(false));
                    let returned = Arc::new(AtomicBool::new(false));
                    let started = Arc::new(AtomicUsize::new(0));

                    let c = Arc::clone(&cancel);
                    let r = Arc::clone(&returned);
                    let a = Arc::clone(&active_after_return);
                    let s = Arc::clone(&started);
                    let cancel_at = (job % 4) * 3 + 1;
                    pool_job.parallel_for_until(
                        200,
                        Arc::new(move |i| {
                            let seen = s.fetch_add(1, Ordering::Relaxed) + 1;
                            if seen >= cancel_at {
                                c.store(true, Ordering::Relaxed);
                            }
                            if i % 7 == 0 {
                                std::thread::yield_now();
                            }
                            if r.load(Ordering::Acquire) {
                                a.store(true, Ordering::Release);
                            }
                        }),
                        Arc::new({
                            let cancel = Arc::clone(&cancel);
                            move || cancel.load(Ordering::Relaxed)
                        }),
                    );
                    returned.store(true, Ordering::Release);
                    assert!(!active_after_return.load(Ordering::Acquire));
                    assert!(started.load(Ordering::Acquire) >= 1);
                    finished_job.fetch_add(1, Ordering::Relaxed);
                });
            }
            pool.wait_idle();
            assert_eq!(finished.load(Ordering::Acquire), 8);
        }
    }

    #[test]
    fn cancel_waits_for_in_flight_items_before_returning() {
        let pool = TaskPool::new(4);
        let cancel = Arc::new(AtomicBool::new(false));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let ran_after_return = Arc::new(AtomicBool::new(false));
        let returned = Arc::new(AtomicBool::new(false));

        let started = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&cancel);
        let f = Arc::clone(&in_flight);
        let r = Arc::clone(&returned);
        let after = Arc::clone(&ran_after_return);
        let s = Arc::clone(&started);
        pool.parallel_for_until(
            100,
            Arc::new(move |i| {
                s.fetch_add(1, Ordering::Relaxed);
                f.fetch_add(1, Ordering::AcqRel);
                if i == 0 {
                    std::thread::sleep(Duration::from_millis(15));
                    c.store(true, Ordering::Relaxed);
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
                if r.load(Ordering::Acquire) {
                    after.store(true, Ordering::Release);
                }
                f.fetch_sub(1, Ordering::AcqRel);
            }),
            Arc::new({
                let cancel = Arc::clone(&cancel);
                move || cancel.load(Ordering::Relaxed)
            }),
        );
        returned.store(true, Ordering::Release);
        assert!(started.load(Ordering::Acquire) >= 1);
        assert_eq!(in_flight.load(Ordering::Acquire), 0);
        assert!(!ran_after_return.load(Ordering::Acquire));
    }

    #[test]
    fn worker_tasks_and_chunks_run_inside_bridge_guard() {
        let pool = TaskPool::new(2);
        let submit_guarded = Arc::new(AtomicBool::new(false));
        let submit_flag = Arc::clone(&submit_guarded);
        pool.submit(move || {
            submit_flag.store(hikari_bridge_guard::inside_guard(), Ordering::Release);
        });
        pool.wait_idle();
        assert!(submit_guarded.load(Ordering::Acquire));

        let all_guarded = Arc::new(AtomicBool::new(true));
        let ran = Arc::new(AtomicUsize::new(0));
        let chunk_flag = Arc::clone(&all_guarded);
        let ran_count = Arc::clone(&ran);
        pool.parallel_for(
            32,
            Arc::new(move |_| {
                ran_count.fetch_add(1, Ordering::Relaxed);
                if !hikari_bridge_guard::inside_guard() {
                    chunk_flag.store(false, Ordering::Release);
                }
            }),
        );
        assert_eq!(ran.load(Ordering::Acquire), 32);
        assert!(all_guarded.load(Ordering::Acquire));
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
    fn parallel_for_propagates_panic_after_helpers_finish() {
        let pool = TaskPool::new(4);
        let in_flight = Arc::new(AtomicUsize::new(0));
        let in_flight_run = Arc::clone(&in_flight);
        let result = hikari_bridge_guard::guard(|| {
            pool.parallel_for(
                64,
                Arc::new(move |i| {
                    in_flight_run.fetch_add(1, Ordering::AcqRel);
                    if i == 5 {
                        in_flight_run.fetch_sub(1, Ordering::AcqRel);
                        panic!("chunk 5 failed");
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    in_flight_run.fetch_sub(1, Ordering::AcqRel);
                }),
            );
        });
        assert_eq!(in_flight.load(Ordering::Acquire), 0);
        let err = result.expect_err("panic must reach caller");
        assert!(
            err.message.contains("chunk 5 failed"),
            "got: {}",
            err.message
        );

        let still_alive = Arc::new(AtomicBool::new(false));
        let still_alive_run = Arc::clone(&still_alive);
        pool.submit(move || {
            still_alive_run.store(true, Ordering::Release);
        });
        pool.wait_idle();
        assert!(still_alive.load(Ordering::Acquire));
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
