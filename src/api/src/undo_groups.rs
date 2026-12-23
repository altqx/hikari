use hikari_document::{ContentId, DocumentId, DocumentSession};

use crate::host::DocumentHost;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoGroupBegin {
    Opened,
    AlreadyOpen,
    OtherCaller,
}

#[derive(Clone, Debug)]
struct Group {
    caller: String,
    document: DocumentId,
    name: String,
    base: ContentId,
    last: ContentId,
}

/// Folds multiple API write steps from one caller on one document into a single history step.
#[derive(Debug, Default)]
pub struct UndoGroups {
    groups: Vec<Group>,
}

impl UndoGroups {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin(
        &mut self,
        caller: &str,
        document: DocumentId,
        name: String,
        now: ContentId,
    ) -> UndoGroupBegin {
        for g in &self.groups {
            if g.caller == caller {
                return UndoGroupBegin::AlreadyOpen;
            }
            if g.document == document {
                return UndoGroupBegin::OtherCaller;
            }
        }
        self.groups.push(Group {
            caller: caller.to_owned(),
            document,
            name,
            base: now,
            last: now,
        });
        UndoGroupBegin::Opened
    }

    pub fn is_open(&self, caller: &str) -> bool {
        self.groups.iter().any(|g| g.caller == caller)
    }

    /// Closes the caller's open group and returns how many steps folded into one.
    pub fn end(&mut self, caller: &str, documents: &mut dyn DocumentHost) -> Option<usize> {
        let idx = self.groups.iter().position(|g| g.caller == caller)?;
        Some(self.close(idx, documents))
    }

    pub fn wrote(&mut self, caller: &str, documents: &dyn DocumentHost) {
        let Some(g) = self.groups.iter_mut().find(|g| g.caller == caller) else {
            return;
        };
        if let Some(session) = documents.session(g.document) {
            g.last = session.content_id();
        }
    }

    pub fn changed(
        &mut self,
        document: DocumentId,
        writer: Option<&str>,
        documents: &mut dyn DocumentHost,
    ) {
        let Some(idx) = self.groups.iter().position(|g| g.document == document) else {
            return;
        };
        if writer.is_some_and(|w| w == self.groups[idx].caller) {
            return;
        }
        if documents
            .session(document)
            .is_some_and(|s| s.content_id() == self.groups[idx].last)
        {
            return;
        }
        self.close(idx, documents);
    }

    fn close(&mut self, idx: usize, documents: &mut dyn DocumentHost) -> usize {
        let g = self.groups.remove(idx);
        let Some(session) = documents.session_mut(g.document) else {
            return 0;
        };
        let from = step_of(session, g.base);
        let to = step_of(session, g.last);
        match (from, to) {
            (Some(f), Some(t)) if t > f && session.fold_steps(g.base, g.last, g.name) => {
                documents.committed(g.document);
                t - f
            }
            _ => 0,
        }
    }
}

fn step_of(session: &DocumentSession, content: ContentId) -> Option<usize> {
    (0..session.history_size()).find(|&i| {
        session
            .step_info(i)
            .is_some_and(|info| info.content == content)
    })
}
