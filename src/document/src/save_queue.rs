use crate::loader::WakeFn;
use crate::state::DocumentId;
use hikari_task_pool::TaskPool;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

/// A file as the queue tells files apart: links followed, also when the file itself doesn't exist yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveTarget(PathBuf);

impl SaveTarget {
    pub fn of(path: &Path) -> Self {
        let found = fs::canonicalize(path).ok().or_else(|| {
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
            let folder = fs::canonicalize(parent.unwrap_or(Path::new("."))).ok()?;
            Some(folder.join(path.file_name()?))
        });
        let path = found.unwrap_or_else(|| path.to_path_buf());
        if cfg!(windows) {
            Self(path.to_string_lossy().to_lowercase().into())
        } else {
            Self(path)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaveTicket(u64);

/// What one save asks for. `work` holds the content as it was when the user asked.
pub struct SaveJob<R, W> {
    pub document: DocumentId,
    pub destination: PathBuf,
    /// Whether the document moves to `destination`.
    pub save_as: bool,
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
    target: SaveTarget,
    save_as: bool,
    /// `None` once it runs.
    work: Option<Box<dyn FnOnce() -> R + Send>>,
    ended: bool,
    waiters: Vec<W>,
}

/// Runs saves in the background, those of one document or to one file in the order the user asked for them.
pub struct SaveQueue<R, W> {
    pool: Arc<TaskPool>,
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
    pub fn new(pool: Arc<TaskPool>, wake: Option<WakeFn>) -> Self {
        let (report, ended) = mpsc::channel();
        Self {
            pool,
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
        let target = SaveTarget::of(&job.destination);
        let ticket = SaveTicket(self.next_ticket);
        self.next_ticket += 1;
        let last = self
            .entries
            .iter_mut()
            .rfind(|e| e.document == job.document || e.target == target);
        if let Some(last) = last
            && last.work.is_some()
            && last.document == job.document
            && last.target == target
            && !last.save_as
            && !job.save_as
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
            target,
            save_as: job.save_as,
            work: Some(job.work),
            ended: false,
            waiters: vec![job.waiter],
        });
        self.start_ready();
        ticket
    }

    fn start_ready(&mut self) {
        for at in 0..self.entries.len() {
            let (earlier, rest) = self.entries.split_at_mut(at);
            let entry = &mut rest[0];
            let follows = earlier
                .iter()
                .any(|e| e.document == entry.document || e.target == entry.target);
            if follows {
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
            self.pool.submit(move || report.answer(work()));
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

    /// Blocks until a running write ends, for an exit that can't be put off. `None` when none runs; what waits
    /// starts only as the ended ones are settled.
    pub fn wait_for_next(&mut self) -> Option<EndedSave<R>> {
        if !self.entries.iter().any(|e| e.work.is_none() && !e.ended) {
            return None;
        }
        let (ticket, result) = self.ended.recv().ok()?;
        self.ended_save(ticket, result)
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

    /// Whether a change of `path` on disk may be a save of ours that isn't settled yet.
    pub fn is_writing(&self, path: &Path) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        let target = SaveTarget::of(path);
        self.entries.iter().any(|e| e.target == target)
    }

    pub fn is_saving(&self, document: DocumentId) -> bool {
        self.entries.iter().any(|e| e.document == document)
    }

    pub fn is_idle(&self) -> bool {
        self.entries.is_empty()
    }

    /// Where the document will be after a Save as that isn't settled yet. A save asked for now goes there, as a
    /// Save as of its own, so it stays right when the first one fails.
    pub fn moving_to(&self, document: DocumentId) -> Option<&Path> {
        self.entries
            .iter()
            .rfind(|e| e.document == document && e.save_as)
            .map(|e| e.destination.as_path())
    }
}
