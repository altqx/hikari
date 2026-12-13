use hikari_document::DocumentId;
use hikari_workspace::{TargetRefusal, Workspace};

// parity: Workspace.FirstDocumentIsTheEditingTarget
#[test]
fn first_document_is_the_editing_target() {
    let mut w = Workspace::new();
    assert_eq!(w.editing_target(), None);
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    assert_eq!(w.editing_target(), Some(a));
    assert_eq!(w.title(b), Some("b.ass"));
    assert_eq!(w.check_content_command(a), Ok(()));
    assert_eq!(
        w.check_content_command(b),
        Err(TargetRefusal::NotEditingTarget)
    );
    assert_eq!(
        w.check_content_command(DocumentId(99)),
        Err(TargetRefusal::NoDocument)
    );
}

// parity: Workspace.ProtectedReferenceRefusesContentCommands
#[test]
fn protected_reference_refuses_content_commands() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let r = w.add("reference.ass");
    assert!(w.set_reference(Some(r)));
    assert_eq!(
        w.check_content_command(r),
        Err(TargetRefusal::ProtectedReference)
    );
    assert!(!w.set_editing_target(r));
    assert!(!w.set_reference(Some(a)));
    assert_eq!(w.editing_target(), Some(a));
}

// parity: Workspace.PromotingTheReferenceIsExplicit
#[test]
fn promoting_the_reference_is_explicit() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let r = w.add("reference.ass");
    assert!(w.set_reference(Some(r)));
    assert!(w.promote_reference());
    assert_eq!(w.editing_target(), Some(r));
    assert_eq!(w.reference(), None);
    assert_eq!(w.check_content_command(r), Ok(()));
    assert!(w.title(a).is_some());
    assert!(!w.promote_reference());
}

// parity: Workspace.RemovingTheTargetSkipsTheReference
#[test]
fn removing_the_target_skips_the_reference() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let r = w.add("reference.ass");
    let c = w.add("c.ass");
    assert!(w.set_reference(Some(r)));
    assert!(w.remove(a));
    assert_eq!(w.editing_target(), Some(c));
    assert!(w.remove(c));
    assert_eq!(w.editing_target(), None);
    assert_eq!(w.reference(), Some(r));
}

// parity: Workspace.TabsLeaveOutTheReference
#[test]
fn tabs_leave_out_the_reference() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let r = w.add("reference.ass");
    let c = w.add("c.ass");
    assert!(w.set_reference(Some(r)));
    assert_eq!(w.tabs(), vec![a, c]);
}

// parity: Workspace.ClosingTheTargetShowsTheNextTabOrTheLast
#[test]
fn closing_the_target_shows_the_next_tab_or_the_last() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    let d = w.add("d.ass");
    assert!(w.set_editing_target(b));
    assert!(w.remove(b));
    assert_eq!(w.editing_target(), Some(c));
    assert!(w.set_editing_target(d));
    assert!(w.remove(d));
    assert_eq!(w.editing_target(), Some(c));
    assert!(w.remove(a));
    assert_eq!(w.editing_target(), Some(c));
}

// parity: Workspace.AReplacementTakesTheTabsPlace
#[test]
fn a_replacement_takes_the_tabs_place() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    assert!(w.set_editing_target(b));
    let n = w.add("new.ass");
    assert!(w.replace(b, n));
    assert_eq!(w.tabs(), vec![a, n, c]);
    assert_eq!(w.editing_target(), Some(n));
    assert_eq!(w.title(b), None);
    assert!(!w.replace(b, n));
}

// parity: Workspace.ATabReferenceStaysATabAndIsProtected
#[test]
fn a_tab_reference_stays_a_tab_and_is_protected() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    assert!(!w.set_tab_reference(a));
    assert!(w.set_tab_reference(b));
    assert_eq!(w.reference(), Some(b));
    assert!(w.reference_is_tab());
    assert_eq!(w.tabs(), vec![a, b, c]);
    assert_eq!(
        w.check_content_command(b),
        Err(TargetRefusal::ProtectedReference)
    );
    assert_eq!(w.editing_target(), Some(a));
    assert!(w.set_tab_reference(c));
    assert_eq!(w.reference(), Some(c));
    assert_eq!(
        w.check_content_command(b),
        Err(TargetRefusal::NotEditingTarget)
    );
}
