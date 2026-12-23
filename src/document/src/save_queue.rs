use crate::atomic::SaveTarget;
use crate::loader::WakeFn;
use crate::state::DocumentId;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

/// Runs one save. It may never end, so it shouldn't keep others from running.
pub type RunFn = Arc<dyn Fn(Box<dyn FnOnce() + Send>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaveTicket(u64);

/// The saves that nobody waits for any more.
#[derive(Debug, PartialEq, Eq)]
pub struct LeftBehind<W> {
    pub tickets: Vec<SaveTicket>,
    pub waiters: Vec<W>,
}

/// What one save asks for. `work` holds the content as it was when the user asked.
pub struct SaveJob<R, W> {
    pub document: DocumentId,
    pub destination: PathBuf,
    /// Every file `work` may write, the one at `destination` first.
    pub targets: Vec<SaveTarget>,
    /// Whether the document moves to `destination`.
    pub save_as: bool,
    /// Whether this makes another file of a saved document. Later saves of the document don't wait for it.
    pub is_copy: bool,
    pub work: Box<dyn FnOnce() -> R + Send>,
    /// Handed back once the save is over, such as what to do next.
    pub waiter: W,
}

/// A write that ended. The queue counts it as running until [`SaveQueue::settle`].
#[derive(Debug, PartialEq, Eq)]
pub struct EndedSave<R> {
    pub ticket: SaveTicket,
    pub document: DocumentId,
    pub destination: PathBuf,
    pub save_as: bool,
    /// `None` when the work stopped without an answer. Nothing can be said about the file then.
    pub result: Option<R>,
}

struct Entry<R, W> {
    ticket: SaveTicket,
    document: DocumentId,
    destination: PathBuf,
    targets: Vec<SaveTarget>,
    save_as: bool,
    is_copy: bool,
    /// `None` once it runs.
    work: Option<Box<dyn FnOnce() -> R + Send>>,
    ended: bool,
    left_behind: bool,
    waiters: Vec<W>,
}

impl<R, W> Entry<R, W> {
    fn writes_any(&self, targets: &[SaveTarget]) -> bool {
        self.targets.iter().any(|target| targets.contains(target))
    }

    fn holds_back(&self, later: &Self) -> bool {
        self.writes_any(&later.targets)
            || (self.document == later.document && !self.left_behind && !self.is_copy)
    }
}

/// Runs saves in the background, those of one document or to one file in the order the user asked for them.
pub struct SaveQueue<R, W> {
    run: RunFn,
    wake: Option<WakeFn>,
    entries: Vec<Entry<R, W>>,
    next_ticket: u64,
    ended: Receiver<(SaveTicket, Option<R>)>,
    report: Sender<(SaveTicket, Option<R>)>,
}

/// Reports when dropped, so work that panics or never runs still ends its save.
struct Report<R> {
    ticket: SaveTicket,
    result: Option<R>,
    to: Sender<(SaveTicket, Option<R>)>,
    wake: Option<WakeFn>,
}

impl<R> Report<R> {
    fn answer(mut self, result: R) {
        self.result = Some(result);
    }
}

impl<R> Drop for Report<R> {
    fn drop(&mut self) {
        let _ = self.to.send((self.ticket, self.result.take()));
        if let Some(wake) = &self.wake {
            wake();
        }
    }
}

impl<R: Send + 'static, W> SaveQueue<R, W> {
    /// `wake` is called from a worker thread when [`poll`](Self::poll) has something to give.
    pub fn new(run: RunFn, wake: Option<WakeFn>) -> Self {
        let (report, ended) = mpsc::channel();
        Self {
            run,
            wake,
            entries: Vec::new(),
            next_ticket: 1,
            ended,
            report,
        }
    }

    /// Starts `job`, or lets it wait for the saves it must follow. A plain save takes the place of a plain save of
    /// the same document that still waits, and then answers for both; a Save as is always written.
    pub fn ask(&mut self, job: SaveJob<R, W>) -> SaveTicket {
        let ticket = SaveTicket(self.next_ticket);
        self.next_ticket += 1;
        let last = self
            .entries
            .iter_mut()
            .rfind(|e| !e.is_copy && (e.document == job.document || e.writes_any(&job.targets)));
        if let Some(last) = last
            && last.work.is_some()
            && last.document == job.document
            && last.targets == job.targets
            && !last.save_as
            && !job.save_as
            && !job.is_copy
        {
            last.ticket = ticket;
            last.work = Some(job.work);
            last.waiters.push(job.waiter);
            return ticket;
        }
        self.entries.push(Entry {
            ticket,
            document: job.document,
            destination: job.destination,
            targets: job.targets,
            save_as: job.save_as,
            is_copy: job.is_copy,
            work: Some(job.work),
            ended: false,
            left_behind: false,
            waiters: vec![job.waiter],
        });
        self.start_ready();
        ticket
    }

    fn start_ready(&mut self) {
        for at in 0..self.entries.len() {
            let (earlier, rest) = self.entries.split_at_mut(at);
            let entry = &mut rest[0];
            if earlier.iter().any(|e| e.holds_back(entry)) {
                continue;
            }
            let Some(work) = entry.work.take() else {
                continue;
            };
            let report = Report {
                ticket: entry.ticket,
                result: None,
                to: self.report.clone(),
                wake: self.wake.clone(),
            };
            (self.run)(Box::new(move || report.answer(work())));
        }
    }

    /// The writes that ended since the last call. Apply each one, then [`settle`](Self::settle) it.
    pub fn poll(&mut self) -> Vec<EndedSave<R>> {
        let ended: Vec<_> = self.ended.try_iter().collect();
        ended
            .into_iter()
            .filter_map(|(ticket, result)| self.ended_save(ticket, result))
            .collect()
    }

    /// Blocks until a running write ends, for an exit that can't be put off. `None` when none runs but those left
    /// behind; what waits starts only as the ended ones are settled.
    pub fn wait_for_next(&mut self) -> Option<EndedSave<R>> {
        let is_awaited = |e: &Entry<R, W>| e.work.is_none() && !e.ended && !e.left_behind;
        while self.entries.iter().any(is_awaited) {
            let (ticket, result) = self.ended.recv().ok()?;
            if let Some(ended) = self.ended_save(ticket, result) {
                return Some(ended);
            }
        }
        None
    }

    /// Lets `waiter` share the answer of the newest save of `document` to `target`; gives it back when there is none.
    pub fn join(&mut self, document: DocumentId, target: &SaveTarget, waiter: W) -> Option<W> {
        let newest = self.entries.iter_mut().rfind(|e| {
            e.document == document && !e.left_behind && e.targets.first() == Some(target)
        });
        match newest {
            Some(entry) => {
                entry.waiters.push(waiter);
                None
            }
            None => Some(waiter),
        }
    }

    /// Stops waiting for the saves of `document` that run, and drops those that wait too with `waiting_too`. Later
    /// saves to other files no longer follow them. A write that runs can't be stopped from here.
    pub fn leave_behind(&mut self, document: DocumentId, waiting_too: bool) -> LeftBehind<W> {
        let mut left = LeftBehind {
            tickets: Vec::new(),
            waiters: Vec::new(),
        };
        self.entries.retain_mut(|e| {
            let runs = e.work.is_none();
            if e.document != document || e.left_behind || !(runs || waiting_too) {
                return true;
            }
            left.tickets.push(e.ticket);
            left.waiters.append(&mut e.waiters);
            e.left_behind = true;
            runs
        });
        self.start_ready();
        left
    }

    /// Whether only running saves of the same document to other files keep this one waiting.
    pub fn is_held_back_by_its_document(&self, ticket: SaveTicket) -> bool {
        let Some(at) = self.entries.iter().position(|e| e.ticket == ticket) else {
            return false;
        };
        let entry = &self.entries[at];
        let mut before = self.entries[..at].iter().filter(|e| e.holds_back(entry));
        let is_other_file = |e: &Entry<R, W>| e.work.is_none() && !e.writes_any(&entry.targets);
        before.clone().next().is_some() && before.all(is_other_file)
    }

    fn ended_save(&mut self, ticket: SaveTicket, result: Option<R>) -> Option<EndedSave<R>> {
        let entry = self.entries.iter_mut().find(|e| e.ticket == ticket)?;
        entry.ended = true;
        Some(EndedSave {
            ticket,
            document: entry.document,
            destination: entry.destination.clone(),
            save_as: entry.save_as,
            result,
        })
    }

    /// Ends a save after its result was applied, starts what waited for it, and gives everyone it answers, in the
    /// order they asked.
    pub fn settle(&mut self, ticket: SaveTicket) -> Vec<W> {
        let Some(at) = self
            .entries
            .iter()
            .position(|e| e.ticket == ticket && e.work.is_none())
        else {
            return Vec::new();
        };
        let entry = self.entries.remove(at);
        self.start_ready();
        entry.waiters
    }

    /// Whether a change of `target` on disk may be a save of ours that isn't settled yet.
    pub fn is_writing(&self, target: &SaveTarget) -> bool {
        self.entries.iter().any(|e| e.targets.contains(target))
    }

    /// Whether a save that somebody waits for writes `target`.
    pub fn is_awaiting(&self, target: &SaveTarget) -> bool {
        let mut awaited = self.entries.iter().filter(|e| !e.left_behind);
        awaited.any(|e| e.targets.contains(target))
    }

    pub fn is_saving_to(&self, document: DocumentId, target: &SaveTarget) -> bool {
        self.entries
            .iter()
            .any(|e| e.document == document && e.targets.contains(target))
    }

    /// The documents with a save that somebody waits for, one for each save.
    pub fn saving(&self) -> impl Iterator<Item = DocumentId> + '_ {
        let awaited = self.entries.iter().filter(|e| !e.left_behind);
        awaited.map(|e| e.document)
    }

    pub fn is_saving(&self, document: DocumentId) -> bool {
        self.entries.iter().any(|e| e.document == document)
    }

    /// Whether `document` is saved, and only copies of it aren't written yet.
    pub fn only_makes_copies(&self, document: DocumentId) -> bool {
        let mut own = self.entries.iter().filter(|e| e.document == document);
        own.clone().next().is_some() && own.all(|e| e.is_copy)
    }

    pub fn is_idle(&self) -> bool {
        self.entries.is_empty()
    }

    /// Where the document will be after a Save as that isn't settled yet. A save asked for now goes there, as a
    /// Save as of its own, so it stays right when the first one fails.
    pub fn moving_to(&self, document: DocumentId) -> Option<&Path> {
        self.entries
            .iter()
            .rfind(|e| e.document == document && e.save_as && !e.left_behind)
            .map(|e| e.destination.as_path())
    }
}
