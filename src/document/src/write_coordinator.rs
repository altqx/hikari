use std::collections::BTreeMap;

use crate::state::{DocumentId, PermitId, WriteOutcome};

/// Platform-normalized identity of a write destination.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DestinationKey(pub String);

impl DestinationKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

/// Reason a save permit request was refused before writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermitRefusal {
    DestinationOwnedByOtherDocument,
    WriteInProgress,
}

/// Reason an authorized permit was refused when starting its write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteRefusal {
    UnknownPermit,
    Revoked,
    StaleDestination,
    AlreadyStarted,
}

/// Terminal write report emitted once per started permit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteResult {
    pub permit: PermitId,
    pub document: DocumentId,
    pub destination: DestinationKey,
    pub revision: u64,
    pub outcome: WriteOutcome,
}

/// Adapter performing the actual filesystem write and reporting completion once via [`WriteCoordinator::complete`].
pub trait FilePort {
    fn start_write(&mut self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>);
    fn request_cancel(&mut self, permit: PermitId);
}

struct Permit {
    document: DocumentId,
    destination: DestinationKey,
    revision: u64,
    association_at_grant: Option<DestinationKey>,
    revoked: bool,
    started: bool,
}

/// Coordinates save permits, destination ownership, cancellation, and terminal result delivery without filesystem I/O.
pub struct WriteCoordinator<P: FilePort, F: FnMut(WriteResult)> {
    port: P,
    on_result: F,
    associations: BTreeMap<DocumentId, DestinationKey>,
    permits: BTreeMap<PermitId, Permit>,
    next_permit: u64,
    ignored_reports: usize,
}

impl<P: FilePort, F: FnMut(WriteResult)> WriteCoordinator<P, F> {
    pub fn new(port: P, on_result: F) -> Self {
        Self {
            port,
            on_result,
            associations: BTreeMap::new(),
            permits: BTreeMap::new(),
            next_permit: 1,
            ignored_reports: 0,
        }
    }

    pub fn port(&self) -> &P {
        &self.port
    }

    pub fn port_mut(&mut self) -> &mut P {
        &mut self.port
    }

    pub fn associate(&mut self, document: DocumentId, destination: DestinationKey) {
        self.associations.insert(document, destination);
    }

    pub fn dissociate(&mut self, document: DocumentId) {
        self.associations.remove(&document);
    }

    pub fn association(&self, document: DocumentId) -> Option<&DestinationKey> {
        self.associations.get(&document)
    }

    fn owner_of(&self, destination: &DestinationKey) -> Option<DocumentId> {
        self.associations
            .iter()
            .find_map(|(&doc, key)| (key == destination).then_some(doc))
    }

    pub fn has_active_permit(&self, destination: &DestinationKey) -> bool {
        self.permits
            .values()
            .any(|p| p.destination == *destination && !p.revoked)
    }

    pub fn ignored_reports(&self) -> usize {
        self.ignored_reports
    }

    pub fn permit_count(&self) -> usize {
        self.permits.len()
    }

    /// Authorizes one write of `revision` to `destination`.
    pub fn request_permit(
        &mut self,
        document: DocumentId,
        destination: DestinationKey,
        revision: u64,
    ) -> Result<PermitId, PermitRefusal> {
        if let Some(owner) = self.owner_of(&destination)
            && owner != document
        {
            return Err(PermitRefusal::DestinationOwnedByOtherDocument);
        }
        if self.has_active_permit(&destination) {
            return Err(PermitRefusal::WriteInProgress);
        }
        let id = PermitId(self.next_permit);
        self.next_permit += 1;
        let association_at_grant = self.association(document).cloned();
        self.permits.insert(
            id,
            Permit {
                document,
                destination,
                revision,
                association_at_grant,
                revoked: false,
                started: false,
            },
        );
        Ok(id)
    }

    /// Revokes an unstarted permit.
    pub fn revoke(&mut self, permit: PermitId) {
        if let Some(entry) = self.permits.get_mut(&permit)
            && !entry.started
        {
            entry.revoked = true;
        }
    }

    /// Submits `snapshot` to the underlying [`FilePort`] if `permit` is still valid and unstarted.
    pub fn write(&mut self, permit: PermitId, snapshot: Vec<u8>) -> Result<(), WriteRefusal> {
        let Some(entry) = self.permits.get(&permit) else {
            return Err(WriteRefusal::UnknownPermit);
        };
        if entry.revoked {
            return Err(WriteRefusal::Revoked);
        }
        if entry.started {
            return Err(WriteRefusal::AlreadyStarted);
        }
        let doc = entry.document;
        let dest = entry.destination.clone();
        let assoc_at_grant = entry.association_at_grant.clone();
        if let Some(owner) = self.owner_of(&dest)
            && owner != doc
        {
            return Err(WriteRefusal::StaleDestination);
        }
        if self.association(doc) != assoc_at_grant.as_ref() {
            return Err(WriteRefusal::StaleDestination);
        }
        let entry = self.permits.get_mut(&permit).expect("permit present");
        entry.started = true;
        self.port.start_write(permit, &dest, snapshot);
        Ok(())
    }

    /// Cancels `permit`, revoking it locally if unstarted or forwarding cancellation to the adapter if started.
    pub fn cancel(&mut self, permit: PermitId) {
        let Some(entry) = self.permits.get_mut(&permit) else {
            return;
        };
        if !entry.started {
            entry.revoked = true;
            return;
        }
        self.port.request_cancel(permit);
    }

    /// Ends an unstarted permit whose bytes never arrived, reporting it as [`WriteOutcome::Failed`].
    pub fn abandon(&mut self, permit: PermitId) {
        let Some(entry) = self.permits.get_mut(&permit) else {
            return;
        };
        if entry.started {
            return;
        }
        entry.started = true;
        self.complete(permit, WriteOutcome::Failed);
    }

    /// Records the terminal outcome reported by the adapter; ignores unknown, unstarted, or duplicate reports.
    pub fn complete(&mut self, permit: PermitId, outcome: WriteOutcome) {
        let started = self.permits.get(&permit).is_some_and(|p| p.started);
        if !started {
            self.ignored_reports += 1;
            return;
        }
        let entry = self.permits.remove(&permit).expect("permit present");
        (self.on_result)(WriteResult {
            permit,
            document: entry.document,
            destination: entry.destination,
            revision: entry.revision,
            outcome,
        });
    }
}
