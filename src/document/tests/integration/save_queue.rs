use crate::io::TempDir;
use hikari_document::{DocumentId, SaveJob, SaveQueue, SaveTarget, atomic_write};
use hikari_task_pool::TaskPool;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const A: DocumentId = DocumentId(1);
const B: DocumentId = DocumentId(2);

type Queue = SaveQueue<bool, &'static str>;

struct Gate {
    started: Receiver<String>,
    starts: Sender<String>,
    open: Sender<()>,
    opened: Arc<Mutex<Receiver<()>>>,
}

impl Gate {
    fn new() -> Self {
        let (starts, started) = channel();
        let (open, opened) = channel();
        Self {
            started,
            starts,
            open,
            opened: Arc::new(Mutex::new(opened)),
        }
    }

    fn ask(&self, queue: &mut Queue, document: DocumentId, path: &Path, text: &'static str) {
        self.ask_as(queue, document, path, text, false);
    }

    fn ask_as(
        &self,
        queue: &mut Queue,
        document: DocumentId,
        path: &Path,
        text: &'static str,
        save_as: bool,
    ) {
        let (starts, opened) = (self.starts.clone(), Arc::clone(&self.opened));
        let destination = path.to_path_buf();
        queue.ask(SaveJob {
            document,
            destination: destination.clone(),
            targets: vec![SaveTarget::of(path)],
            save_as,
            is_copy: false,
            work: Box::new(move || {
                starts.send(text.to_owned()).unwrap();
                opened.lock().unwrap().recv().unwrap();
                atomic_write(&destination, text.as_bytes(), None).is_ok()
            }),
            waiter: text,
        });
    }

    /// Lets the running write end and settles it.
    fn finish_one(&self, queue: &mut Queue) -> Vec<&'static str> {
        self.open.send(()).unwrap();
        let ended = queue.wait_for_next().unwrap();
        assert_eq!(ended.result, Some(true));
        queue.settle(ended.ticket)
    }
}

fn queue() -> Queue {
    let pool = TaskPool::new(4);
    SaveQueue::new(Arc::new(move |save| pool.submit(save)), None)
}

#[test]
fn waiting_plain_saves_collapse_into_the_newest_and_answer_everyone() {
    let dir = TempDir::new("save-queue");
    let path = dir.path().join("ep.ass");
    let (gate, mut queue) = (Gate::new(), queue());
    gate.ask(&mut queue, A, &path, "first");
    assert_eq!(gate.started.recv().unwrap(), "first");
    gate.ask(&mut queue, A, &path, "second");
    gate.ask(&mut queue, A, &path, "third");
    assert!(queue.poll().is_empty());

    assert_eq!(gate.finish_one(&mut queue), ["first"]);
    assert_eq!(gate.started.recv().unwrap(), "third");
    assert_eq!(fs::read(&path).unwrap(), b"first");
    assert_eq!(gate.finish_one(&mut queue), ["second", "third"]);
    assert_eq!(fs::read(&path).unwrap(), b"third");
    assert!(queue.is_idle());
}

#[test]
fn a_save_as_is_always_written_and_saves_of_a_document_or_a_file_keep_their_order() {
    let dir = TempDir::new("save-queue");
    let [one, two] = ["one.ass", "two.ass"].map(|n| dir.path().join(n));
    let (gate, mut queue) = (Gate::new(), queue());
    gate.ask(&mut queue, A, &one, "a plain");
    gate.ask_as(&mut queue, A, &two, "a as", true);
    assert_eq!(queue.moving_to(A), Some(two.as_path()));
    gate.ask_as(&mut queue, A, &two, "a as again", true);
    gate.ask(&mut queue, A, &one, "a plain again");
    gate.ask(&mut queue, B, &two, "b to the same file");
    assert_eq!(gate.started.recv().unwrap(), "a plain");
    gate.ask(&mut queue, B, &two, "b newest");

    assert_eq!(gate.finish_one(&mut queue), ["a plain"]);
    assert_eq!(gate.started.recv().unwrap(), "a as");
    assert_eq!(gate.finish_one(&mut queue), ["a as"]);
    assert_eq!(gate.started.recv().unwrap(), "a as again");
    assert_eq!(gate.finish_one(&mut queue), ["a as again"]);
    let mut last = [gate.finish_one(&mut queue), gate.finish_one(&mut queue)];
    last.sort();
    assert_eq!(
        last,
        [
            vec!["a plain again"],
            vec!["b to the same file", "b newest"]
        ]
    );
    assert_eq!(fs::read(&two).unwrap(), b"b newest");
    assert_eq!(fs::read(&one).unwrap(), b"a plain again");
}

#[test]
fn documents_and_files_apart_are_written_at_the_same_time() {
    let dir = TempDir::new("save-queue");
    let (gate, mut queue) = (Gate::new(), queue());
    gate.ask(&mut queue, A, &dir.path().join("a.ass"), "a");
    gate.ask(&mut queue, B, &dir.path().join("b.ass"), "b");
    let mut started = [gate.started.recv().unwrap(), gate.started.recv().unwrap()];
    started.sort();
    assert_eq!(started, ["a", "b"]);
    gate.finish_one(&mut queue);
    gate.finish_one(&mut queue);
}

#[test]
fn a_file_counts_as_being_written_until_its_save_is_settled() {
    let dir = TempDir::new("save-queue");
    let path = dir.path().join("ep.ass");
    let (gate, mut queue) = (Gate::new(), queue());
    gate.ask(&mut queue, A, &path, "text");
    let spelled = dir.path().join(".").join("ep.ass");
    assert!(queue.is_writing(&SaveTarget::of(&spelled)) && queue.is_saving(A));
    assert!(!queue.is_writing(&SaveTarget::of(&dir.path().join("other.ass"))));

    gate.open.send(()).unwrap();
    let ended = queue.wait_for_next().unwrap();
    assert!(path.exists() && queue.is_writing(&SaveTarget::of(&path)));
    queue.settle(ended.ticket);
    assert!(!queue.is_writing(&SaveTarget::of(&path)) && !queue.is_saving(A));
    assert_eq!(queue.wait_for_next(), None);
}

#[cfg(unix)]
#[test]
fn a_link_and_its_file_are_one_target() {
    let dir = TempDir::new("save-queue");
    let (path, link) = (dir.path().join("ep.ass"), dir.path().join("link.ass"));
    fs::write(&path, b"old").unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let (gate, mut queue) = (Gate::new(), queue());
    gate.ask(&mut queue, A, &path, "text");
    assert!(queue.is_writing(&SaveTarget::of(&link)));
    gate.finish_one(&mut queue);
}

#[test]
fn work_that_fails_or_panics_ends_its_save_and_lets_the_next_one_run() {
    let dir = TempDir::new("save-queue");
    let blocked = dir.path().join("file");
    fs::write(&blocked, b"").unwrap();
    let unwritable = blocked.join("ep.ass");
    let mut queue = queue();
    let mut ask = |work: Box<dyn FnOnce() -> bool + Send>, waiter| {
        queue.ask(SaveJob {
            document: A,
            destination: unwritable.clone(),
            targets: vec![SaveTarget::of(&unwritable)],
            save_as: true,
            is_copy: false,
            work,
            waiter,
        })
    };
    let to = unwritable.clone();
    ask(Box::new(|| panic!("encoder")), "panics");
    ask(
        Box::new(move || atomic_write(&to, b"text", None).is_ok()),
        "fails",
    );
    for (result, waiter) in [(None, "panics"), (Some(false), "fails")] {
        let ended = queue.wait_for_next().unwrap();
        assert_eq!(ended.result, result);
        assert_eq!(queue.settle(ended.ticket), [waiter]);
    }
    assert!(queue.is_idle());
}

#[test]
fn a_save_that_writes_two_files_keeps_its_order_with_saves_of_either() {
    let dir = TempDir::new("save-queue");
    let [hss, ass] = ["ep.hss", "ep.ass"].map(|name| dir.path().join(name));
    let (gate, mut queue) = (Gate::new(), queue());
    let (starts, opened) = (gate.starts.clone(), Arc::clone(&gate.opened));
    let made = ass.clone();
    queue.ask(SaveJob {
        document: A,
        destination: hss.clone(),
        targets: vec![SaveTarget::of(&hss), SaveTarget::of(&ass)],
        save_as: false,
        is_copy: false,
        work: Box::new(move || {
            starts.send("hss".to_owned()).unwrap();
            opened.lock().unwrap().recv().unwrap();
            atomic_write(&made, b"made", None).is_ok()
        }),
        waiter: "hss",
    });
    gate.ask(&mut queue, B, &ass, "by hand");
    assert_eq!(gate.started.recv().unwrap(), "hss");
    assert!(gate.started.try_recv().is_err(), "the .ass has to wait");
    assert_eq!(gate.finish_one(&mut queue), ["hss"]);
    assert_eq!(gate.finish_one(&mut queue), ["by hand"]);
    assert_eq!(fs::read(&ass).unwrap(), b"by hand");
}

#[test]
fn a_save_left_behind_holds_back_only_saves_to_its_own_file() {
    let dir = TempDir::new("save-queue");
    let [dead, local, third] = ["dead", "local", "third"].map(|name| dir.path().join(name));
    let (gate, mut queue) = (Gate::new(), queue());
    gate.ask(&mut queue, A, &dead, "hangs");
    assert_eq!(gate.started.recv().unwrap(), "hangs");
    let started = Arc::new(Mutex::new(Vec::new()));
    let ask = |queue: &mut Queue, path: &Path, text: &'static str| {
        let started = Arc::clone(&started);
        queue.ask(SaveJob {
            document: A,
            destination: path.to_path_buf(),
            targets: vec![SaveTarget::of(path)],
            save_as: true,
            is_copy: false,
            work: Box::new(move || {
                started.lock().unwrap().push(text);
                true
            }),
            waiter: text,
        })
    };
    let first = ask(&mut queue, &local, "local");
    let second = ask(&mut queue, &third, "third");
    assert!(queue.is_held_back_by_its_document(first));
    assert!(!queue.is_held_back_by_its_document(second));

    assert_eq!(queue.leave_behind(A, false).waiters, ["hangs"]);
    for waiter in ["local", "third"] {
        let ended = queue.wait_for_next().unwrap();
        assert_eq!(queue.settle(ended.ticket), [waiter]);
    }
    assert_eq!(*started.lock().unwrap(), ["local", "third"]);

    ask(&mut queue, &dead, "after the dead one");
    assert_eq!(queue.wait_for_next(), None);
    assert!(queue.saving().eq([A]));
    assert_eq!(queue.leave_behind(A, true).waiters, ["after the dead one"]);
    assert_eq!(queue.saving().next(), None);
    gate.open.send(()).unwrap();
}

#[test]
fn a_copy_that_is_being_made_holds_back_only_what_writes_its_file() {
    let dir = TempDir::new("save-queue");
    let [hss, ass] = ["ep.hss", "ep.ass"].map(|name| dir.path().join(name));
    let (gate, mut queue) = (Gate::new(), queue());
    let (starts, opened) = (gate.starts.clone(), Arc::clone(&gate.opened));
    queue.ask(SaveJob {
        document: A,
        destination: ass.clone(),
        targets: vec![SaveTarget::of(&ass)],
        save_as: false,
        is_copy: true,
        work: Box::new(move || {
            starts.send("copy".to_owned()).unwrap();
            opened.lock().unwrap().recv().is_ok()
        }),
        waiter: "copy",
    });
    assert_eq!(gate.started.recv().unwrap(), "copy");
    assert!(queue.only_makes_copies(A));
    gate.ask(&mut queue, B, &ass, "by hand");
    gate.ask(&mut queue, A, &hss, "newer");
    assert_eq!(gate.started.recv().unwrap(), "newer");
    assert!(gate.started.try_recv().is_err(), "the .ass has to wait");
    assert!(!queue.only_makes_copies(A));
    let mut answered = [(); 3].map(|()| gate.finish_one(&mut queue)).concat();
    answered.sort_unstable();
    assert_eq!(answered, ["by hand", "copy", "newer"]);
    assert_eq!(fs::read(&ass).unwrap(), b"by hand");
}
