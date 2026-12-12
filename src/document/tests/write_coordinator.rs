use std::cell::RefCell;
use std::rc::Rc;

use hikari_document::{
    DestinationKey, DocumentId, FilePort, PermitId, PermitRefusal, WriteCoordinator, WriteOutcome,
    WriteRefusal, WriteResult,
};

#[derive(Default)]
struct FakePort {
    started: Vec<(PermitId, DestinationKey, usize)>,
    cancel_requests: Vec<PermitId>,
}

impl FilePort for FakePort {
    fn start_write(&mut self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
        self.started
            .push((permit, destination.clone(), bytes.len()));
    }

    fn request_cancel(&mut self, permit: PermitId) {
        self.cancel_requests.push(permit);
    }
}

type Results = Rc<RefCell<Vec<WriteResult>>>;

fn harness() -> (WriteCoordinator<FakePort, impl FnMut(WriteResult)>, Results) {
    let results = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&results);
    let coordinator = WriteCoordinator::new(FakePort::default(), move |r| {
        sink.borrow_mut().push(r);
    });
    (coordinator, results)
}

fn doc(id: u64) -> DocumentId {
    DocumentId(id)
}

fn dest(path: &str) -> DestinationKey {
    DestinationKey::new(path)
}

fn snapshot(n: usize) -> Vec<u8> {
    vec![b'x'; n]
}

// parity: Fixture.SaveToOwnDestinationPublishesOneTerminalResult
#[test]
fn save_to_own_destination_publishes_one_terminal_result() {
    let (mut coordinator, results) = harness();
    let a = doc(1);
    let file_a = dest("/subs/a.ass");
    coordinator.associate(a, file_a.clone());
    let permit = coordinator.request_permit(a, file_a, 7).expect("permit");
    coordinator.write(permit, snapshot(10)).expect("write");
    assert_eq!(coordinator.port().started.len(), 1);
    assert_eq!(coordinator.port().started[0].2, 10);
    assert!(results.borrow().is_empty());

    coordinator.complete(permit, WriteOutcome::Written);
    coordinator.complete(permit, WriteOutcome::Failed);
    let out = results.borrow();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].outcome, WriteOutcome::Written);
    assert_eq!(out[0].revision, 7);
    assert_eq!(coordinator.ignored_reports(), 1);
}

// parity: Fixture.SaveAsOntoAnotherOpenDocumentIsBlocked
#[test]
fn save_as_onto_another_open_document_is_blocked() {
    let (mut coordinator, _) = harness();
    let (a, b) = (doc(1), doc(2));
    let (file_a, file_b, fresh) = (
        dest("/subs/a.ass"),
        dest("/subs/b.ass"),
        dest("/subs/new.ass"),
    );
    coordinator.associate(a, file_a);
    coordinator.associate(b, file_b.clone());
    assert_eq!(
        coordinator.request_permit(a, file_b, 1),
        Err(PermitRefusal::DestinationOwnedByOtherDocument)
    );
    assert!(coordinator.request_permit(a, fresh, 1).is_ok());
}

// parity: Fixture.OverlappingWritesToOneDestinationAreRefused
#[test]
fn overlapping_writes_to_one_destination_are_refused() {
    let (mut coordinator, _) = harness();
    let a = doc(1);
    let file_a = dest("/subs/a.ass");
    coordinator.associate(a, file_a.clone());
    let first = coordinator
        .request_permit(a, file_a.clone(), 1)
        .expect("first permit");
    assert_eq!(
        coordinator.request_permit(a, file_a.clone(), 2),
        Err(PermitRefusal::WriteInProgress)
    );
    coordinator.write(first, snapshot(4)).expect("start first");
    assert_eq!(
        coordinator.request_permit(a, file_a.clone(), 2),
        Err(PermitRefusal::WriteInProgress)
    );
    coordinator.complete(first, WriteOutcome::Written);
    assert!(coordinator.request_permit(a, file_a, 2).is_ok());
}

// parity: Fixture.RevokedPermitNeverWrites
#[test]
fn revoked_permit_never_writes() {
    let (mut coordinator, _) = harness();
    let a = doc(1);
    let file_a = dest("/subs/a.ass");
    coordinator.associate(a, file_a.clone());
    let permit = coordinator
        .request_permit(a, file_a.clone(), 1)
        .expect("permit");
    coordinator.revoke(permit);
    assert_eq!(
        coordinator.write(permit, snapshot(4)),
        Err(WriteRefusal::Revoked)
    );
    assert!(coordinator.port().started.is_empty());
    assert!(!coordinator.has_active_permit(&file_a));
}

// parity: Fixture.StaleDestinationIsRefused
#[test]
fn stale_destination_is_refused() {
    let (mut coordinator, _) = harness();
    let (a, b) = (doc(1), doc(2));
    let (file_a, file_b, fresh) = (
        dest("/subs/a.ass"),
        dest("/subs/b.ass"),
        dest("/subs/new.ass"),
    );
    let permit = coordinator
        .request_permit(a, fresh.clone(), 1)
        .expect("permit");
    coordinator.associate(b, fresh);
    assert_eq!(
        coordinator.write(permit, snapshot(4)),
        Err(WriteRefusal::StaleDestination)
    );
    coordinator.associate(a, file_a.clone());
    let own = coordinator.request_permit(a, file_a, 2).expect("own");
    coordinator.associate(a, file_b);
    assert_eq!(
        coordinator.write(own, snapshot(4)),
        Err(WriteRefusal::StaleDestination)
    );
    assert!(coordinator.port().started.is_empty());
}

// parity: Fixture.PermitWritesAtMostOnce
#[test]
fn permit_writes_at_most_once() {
    let (mut coordinator, _) = harness();
    let permit = coordinator
        .request_permit(doc(1), dest("/subs/new.ass"), 1)
        .expect("permit");
    coordinator.write(permit, snapshot(4)).expect("first write");
    assert_eq!(
        coordinator.write(permit, snapshot(4)),
        Err(WriteRefusal::AlreadyStarted)
    );
    assert_eq!(
        coordinator.write(PermitId(99), snapshot(4)),
        Err(WriteRefusal::UnknownPermit)
    );
}

// parity: Fixture.CancelIsResolvedByTheAdapter
#[test]
fn cancel_is_resolved_by_the_adapter() {
    let (mut coordinator, results) = harness();
    let a = doc(1);
    let early = coordinator
        .request_permit(a, dest("/subs/new.ass"), 1)
        .expect("early");
    coordinator.write(early, snapshot(4)).expect("start early");
    coordinator.cancel(early);
    assert_eq!(coordinator.port().cancel_requests.len(), 1);
    coordinator.complete(early, WriteOutcome::Cancelled);

    let late = coordinator
        .request_permit(a, dest("/subs/b.ass"), 1)
        .expect("late");
    coordinator.write(late, snapshot(4)).expect("start late");
    coordinator.cancel(late);
    coordinator.complete(late, WriteOutcome::Written);

    let out = results.borrow();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].outcome, WriteOutcome::Cancelled);
    assert_eq!(out[1].outcome, WriteOutcome::Written);
}

// parity: Fixture.CancelBeforeStartNeedsNoAdapter
#[test]
fn cancel_before_start_needs_no_adapter() {
    let (mut coordinator, results) = harness();
    let permit = coordinator
        .request_permit(doc(1), dest("/subs/new.ass"), 1)
        .expect("permit");
    coordinator.cancel(permit);
    assert!(coordinator.port().cancel_requests.is_empty());
    assert_eq!(
        coordinator.write(permit, snapshot(4)),
        Err(WriteRefusal::Revoked)
    );
    assert!(results.borrow().is_empty());
}

// parity: Fixture.ReportsForUnstartedOrUnknownPermitsAreIgnored
#[test]
fn reports_for_unstarted_or_unknown_permits_are_ignored() {
    let (mut coordinator, results) = harness();
    let permit = coordinator
        .request_permit(doc(1), dest("/subs/new.ass"), 1)
        .expect("permit");
    coordinator.complete(permit, WriteOutcome::Written);
    coordinator.complete(PermitId(42), WriteOutcome::Written);
    assert!(results.borrow().is_empty());
    assert_eq!(coordinator.ignored_reports(), 2);
}

// parity: Fixture.UncertainDurabilityIsItsOwnOutcome
#[test]
fn uncertain_durability_is_its_own_outcome() {
    let (mut coordinator, results) = harness();
    let permit = coordinator
        .request_permit(doc(1), dest("/subs/new.ass"), 3)
        .expect("permit");
    coordinator.write(permit, snapshot(4)).expect("start");
    coordinator.complete(permit, WriteOutcome::DurabilityUncertain);
    let out = results.borrow();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].outcome, WriteOutcome::DurabilityUncertain);
}

// parity: Fixture.ThousandSavesLeaveNoPermitsBehind
#[test]
fn thousand_saves_leave_no_permits_behind() {
    let (mut coordinator, results) = harness();
    let a = doc(1);
    let file_a = dest("/subs/a.ass");
    coordinator.associate(a, file_a.clone());
    let before = coordinator.permit_count();
    for revision in 1..=1000u64 {
        let permit = coordinator
            .request_permit(a, file_a.clone(), revision)
            .expect("permit");
        coordinator.write(permit, snapshot(4)).expect("write");
        coordinator.complete(permit, WriteOutcome::Written);
    }
    assert_eq!(results.borrow().len(), 1000);
    assert_eq!(coordinator.permit_count(), before);
}

// parity: Fixture.AFinishedPermitCannotWriteAgain
#[test]
fn a_finished_permit_cannot_write_again() {
    let (mut coordinator, _) = harness();
    let permit = coordinator
        .request_permit(doc(1), dest("/subs/new.ass"), 1)
        .expect("permit");
    coordinator.write(permit, snapshot(4)).expect("start");
    coordinator.complete(permit, WriteOutcome::Written);
    assert!(coordinator.write(permit, snapshot(4)).is_err());
    coordinator.cancel(permit);
    assert!(coordinator.port().cancel_requests.is_empty());
    assert_eq!(coordinator.port().started.len(), 1);
}
