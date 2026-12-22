use crate::{DestinationKey, DocumentId, PermitId, WriteOutcome, WriteResult};
use std::collections::{BTreeMap, HashMap};

/// Abstraction over a durable asynchronous file writer used by [`WriteCoordinator`].
pub trait FileWritePort {
    fn start_write(&self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>);
    fn request_cancel(&self, permit: PermitId);
}

struct ActivePermit {
    document: DocumentId,
    destination: DestinationKey,
    revision: u64,
    started: bool,
}

type ResultCallback = Box<dyn FnMut(WriteResult) + Send + 'static>;

/// Issues write permits per document/destination and routes terminal outcomes back to the caller.
pub struct WriteCoordinator<'a, P: FileWritePort> {
    port: &'a P,
    on_result: ResultCallback,
    associations: HashMap<DocumentId, DestinationKey>,
    permits: BTreeMap<PermitId, ActivePermit>,
    next_permit: u64,
}

impl<'a, P: FileWritePort> WriteCoordinator<'a, P> {
    pub fn new(port: &'a P, on_result: impl FnMut(WriteResult) + Send + 'static) -> Self {
        Self {
            port,
            on_result: Box::new(on_result),
            associations: HashMap::new(),
            permits: BTreeMap::new(),
            next_permit: 1,
        }
    }

    pub fn associate(&mut self, document: DocumentId, destination: DestinationKey) {
        self.associations.insert(document, destination);
    }

    pub fn destination(&self, document: DocumentId) -> Option<&DestinationKey> {
        self.associations.get(&document)
    }

    pub fn request_permit(
        &mut self,
        document: DocumentId,
        destination: DestinationKey,
        revision: u64,
    ) -> Option<PermitId> {
        if self
            .permits
            .values()
            .any(|active| active.destination == destination)
        {
            return None;
        }
        let permit = PermitId(self.next_permit);
        self.next_permit += 1;
        self.permits.insert(
            permit,
            ActivePermit {
                document,
                destination,
                revision,
                started: false,
            },
        );
        Some(permit)
    }

    pub fn write(&mut self, permit: PermitId, bytes: Vec<u8>) -> bool {
        let Some(active) = self.permits.get_mut(&permit) else {
            return false;
        };
        if active.started {
            return false;
        }
        active.started = true;
        let destination = active.destination.clone();
        self.port.start_write(permit, &destination, bytes);
        true
    }

    pub fn cancel(&mut self, permit: PermitId) {
        if self.permits.contains_key(&permit) {
            self.port.request_cancel(permit);
        }
    }

    pub fn complete(&mut self, permit: PermitId, outcome: WriteOutcome) {
        let Some(active) = self.permits.remove(&permit) else {
            return;
        };
        if !active.started {
            return;
        }
        if matches!(
            outcome,
            WriteOutcome::Written | WriteOutcome::DurabilityUncertain
        ) {
            self.associations
                .insert(active.document, active.destination.clone());
        }
        (self.on_result)(WriteResult {
            document: active.document,
            destination: active.destination,
            revision: active.revision,
            outcome,
        });
    }
}
