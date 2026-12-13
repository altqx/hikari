use hikari_workspace::file_write_queue::FileWriteQueue;
use std::sync::{Arc, Condvar, Mutex};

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
