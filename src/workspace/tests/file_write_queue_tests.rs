use hikari_workspace::file_write_queue::FileWriteQueue;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct Gate {
    open: Mutex<bool>,
    cvar: Condvar,
}

impl Gate {
    fn new() -> Self {
        Self {
            open: Mutex::new(false),
            cvar: Condvar::new(),
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cvar.notify_all();
    }

    fn wait(&self) {
        let mut guard = self.open.lock().unwrap();
        while !*guard {
            guard = self.cvar.wait(guard).unwrap();
        }
    }
}

// parity: FileWriteQueueTest::aNewerWriteReplacesTheOneWaitingForItsKey
#[test]
fn a_newer_write_replaces_the_one_waiting_for_its_key() {
    let written = Arc::new(Mutex::new(Vec::<String>::new()));
    let done = Arc::new(Mutex::new(Vec::<String>::new()));
    let started = Arc::new(Gate::new());
    let release = Arc::new(Gate::new());

    let queue = FileWriteQueue::new();
    {
        let written = Arc::clone(&written);
        let done = Arc::clone(&done);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        queue.put(
            "a",
            move || {
                started.open();
                release.wait();
                written.lock().unwrap().push(String::from("a1"));
                true
            },
            Some(Box::new(move |_| {
                done.lock().unwrap().push(String::from("a1"));
            })),
        );
    }
    started.wait();

    for version in ["a2", "a3"] {
        let written = Arc::clone(&written);
        let done = Arc::clone(&done);
        queue.put(
            "a",
            move || {
                written.lock().unwrap().push(version.to_owned());
                true
            },
            Some(Box::new(move |_| {
                done.lock().unwrap().push(version.to_owned());
            })),
        );
    }
    {
        let written = Arc::clone(&written);
        queue.put(
            "b",
            move || {
                written.lock().unwrap().push(String::from("b1"));
                false
            },
            None,
        );
    }

    release.open();
    queue.finish_writes();
    assert_eq!(*written.lock().unwrap(), vec!["a1", "a3", "b1"]);
    assert_eq!(*done.lock().unwrap(), vec!["a1", "a3"]);
}

// parity: FileWriteQueueTest::doneHearsWhetherTheWriteWorked
#[test]
fn done_hears_whether_the_write_worked() {
    let queue = FileWriteQueue::new();
    let heard = Arc::new(Mutex::new(None::<bool>));
    {
        let heard = Arc::clone(&heard);
        queue.put(
            "a",
            || false,
            Some(Box::new(move |ok| {
                *heard.lock().unwrap() = Some(ok);
            })),
        );
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while heard.lock().unwrap().is_none() {
        queue.drain_done();
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(*heard.lock().unwrap(), Some(false));

    {
        let heard = Arc::clone(&heard);
        queue.put(
            "a",
            || true,
            Some(Box::new(move |ok| {
                *heard.lock().unwrap() = Some(ok);
            })),
        );
    }
    queue.finish_writes();
    assert_eq!(*heard.lock().unwrap(), Some(true));
}

// parity: FileWriteQueueTest::aSlowWriteLeavesTheEventLoopRunning
#[test]
fn a_slow_write_leaves_the_event_loop_running() {
    let queue = FileWriteQueue::new();
    queue.set_before_each_write(|| thread::sleep(Duration::from_millis(250)));

    let finished = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    {
        let finished = Arc::clone(&finished);
        queue.put(
            "a",
            || true,
            Some(Box::new(move |_| {
                finished.store(true, Ordering::SeqCst);
            })),
        );
    }
    assert!(start.elapsed() < Duration::from_millis(100));

    let mut ticks = 0usize;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !finished.load(Ordering::SeqCst) {
        queue.drain_done();
        ticks += 1;
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(ticks >= 10, "expected responsive loop ticks, got {ticks}");
}

// parity: FileWriteQueueTest::destructionWaitsForEveryQueuedWrite
#[test]
fn destruction_waits_for_every_queued_write() {
    let written = Arc::new(AtomicUsize::new(0));
    {
        let queue = FileWriteQueue::new();
        queue.set_before_each_write(|| thread::sleep(Duration::from_millis(40)));
        for key in ["a", "b", "c"] {
            let written = Arc::clone(&written);
            queue.put(
                key,
                move || {
                    written.fetch_add(1, Ordering::SeqCst);
                    true
                },
                None,
            );
        }
    }
    assert_eq!(written.load(Ordering::SeqCst), 3);
}
