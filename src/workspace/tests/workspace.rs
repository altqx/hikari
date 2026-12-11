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

// parity: Workspace.ChoosingATabReferencesTabEndsTheReference
#[test]
fn choosing_a_tab_references_tab_ends_the_reference() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    assert!(w.set_tab_reference(b));
    assert!(w.set_editing_target(b));
    assert_eq!(w.editing_target(), Some(b));
    assert_eq!(w.reference(), None);
    assert!(!w.reference_is_tab());
    assert_eq!(w.check_content_command(b), Ok(()));
    assert_eq!(w.tabs(), vec![a, b]);
    let r = w.add("reference.ass");
    assert!(w.set_reference(Some(r)));
    assert!(!w.reference_is_tab());
    assert!(!w.set_editing_target(r));
    assert_eq!(w.tabs(), vec![a, b]);
}

// parity: Workspace.ClosingTheTargetBeforeATabReferenceEndsTheReference
#[test]
fn closing_the_target_before_a_tab_reference_ends_the_reference() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    assert!(w.set_tab_reference(b));
    assert!(w.remove(a));
    assert_eq!(w.editing_target(), Some(b));
    assert_eq!(w.reference(), None);
    assert!(w.set_tab_reference(c));
    assert!(w.remove(c));
    assert_eq!(w.reference(), None);
    assert_eq!(w.editing_target(), Some(b));
}

// parity: Workspace.EndingAReferenceKeepsItsDocumentOpen
#[test]
fn ending_a_reference_keeps_its_document_open() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let r = w.add("reference.ass");
    let c = w.add("c.ass");
    assert!(w.set_reference(Some(r)));
    assert_eq!(w.tabs(), vec![a, c]);
    assert!(w.set_tab_reference(c));
    assert_eq!(w.tabs(), vec![a, r, c]);
    assert!(w.set_reference(None));
    assert_eq!(w.tabs(), vec![a, r, c]);
    assert_eq!(w.reference(), None);
}

// parity: Workspace.SwappingTabsKeepsTheRoles
#[test]
fn swapping_tabs_keeps_the_roles() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let r = w.add("reference.ass");
    assert!(w.set_reference(Some(r)));
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    assert!(w.set_editing_target(c));
    assert!(w.swap_tabs(0, 2));
    assert_eq!(w.tabs(), vec![c, b, a]);
    assert_eq!(w.editing_target(), Some(c));
    assert_eq!(w.reference(), Some(r));
    assert!(w.swap_tabs(1, 1));
    assert_eq!(w.tabs(), vec![c, b, a]);
    assert!(!w.swap_tabs(0, 3));
    assert_eq!(w.documents().len(), 4);
}

// parity: Workspace.EachWindowKeepsItsOwnTabsAndCurrentTab
#[test]
fn each_window_keeps_its_own_tabs_and_current_tab() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    assert!(w.set_editing_target(b));
    assert!(w.activate_window(1));
    assert_eq!(w.editing_target(), None);
    assert!(w.tabs().is_empty());
    let c = w.add("c.ass");
    assert_eq!(w.editing_target(), Some(c));
    assert_eq!(w.tabs(), vec![c]);
    assert_eq!(w.tabs_in(0), vec![a, b]);
    assert_eq!(w.all_tabs(), vec![a, b, c]);
    assert_eq!(w.current_tab(0), Some(b));
    assert_eq!(w.current_tab(1), Some(c));
    assert_eq!(
        w.check_content_command(b),
        Err(TargetRefusal::NotEditingTarget)
    );

    assert!(w.activate_window(0));
    assert_eq!(w.editing_target(), Some(b));
    assert!(!w.activate_window(0));
    assert_eq!(w.current_tab(1), Some(c));
}

// parity: Workspace.ChoosingAnotherWindowsTabActivatesThatWindow
#[test]
fn choosing_another_windows_tab_activates_that_window() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    w.activate_window(1);
    let c = w.add("c.ass");
    assert!(w.set_editing_target(a));
    assert_eq!(w.active_window(), 0);
    assert_eq!(w.current_tab(1), Some(c));
}

// parity: Workspace.ClosingAnInactiveWindowsCurrentTabPassesWithinThatWindow
#[test]
fn closing_an_inactive_windows_current_tab_passes_within_that_window() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    w.activate_window(1);
    let c = w.add("c.ass");
    let d = w.add("d.ass");
    w.activate_window(0);
    assert!(w.remove(c));
    assert_eq!(w.editing_target(), Some(a));
    assert_eq!(w.current_tab(1), Some(d));
    assert!(w.remove(d));
    assert_eq!(w.current_tab(1), None);
}

// parity: Workspace.RemovingAWindowDropsItsDocumentsAndReturnsToTheFirst
#[test]
fn removing_a_window_drops_its_documents_and_returns_to_the_first() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    w.activate_window(1);
    let c = w.add("c.ass");
    assert_eq!(w.remove_window(1), vec![c]);
    assert_eq!(w.active_window(), 0);
    assert_eq!(w.editing_target(), Some(a));
    assert_eq!(w.all_tabs(), vec![a]);
}

// parity: Workspace.AMovedTabBecomesCurrentInItsNewWindowAtTheIndex
#[test]
fn a_moved_tab_becomes_current_in_its_new_window_at_the_index() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    w.set_editing_target(b);
    w.activate_window(1);
    let d = w.add("d.ass");
    let e = w.add("e.ass");
    w.set_editing_target(b);
    assert!(w.move_tab(b, 1, 1));
    assert_eq!(w.tabs_in(1), vec![d, b, e]);
    assert_eq!(w.tabs_in(0), vec![a, c]);
    assert_eq!(w.active_window(), 1);
    assert_eq!(w.editing_target(), Some(b));
    assert_eq!(w.current_tab(0), Some(c));
    assert_eq!(w.window(b), Some(1));
}

// parity: Workspace.AMovedTabPastTheEndGoesLastAndAnInactiveCurrentPassesOn
#[test]
fn a_moved_tab_past_the_end_goes_last_and_an_inactive_current_passes_on() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    w.activate_window(1);
    let d = w.add("d.ass");
    assert!(w.move_tab(a, 1, 9));
    assert_eq!(w.tabs_in(1), vec![d, a]);
    assert_eq!(w.current_tab(0), Some(b));
    assert!(w.move_tab(b, 1, 0));
    assert_eq!(w.tabs_in(1), vec![b, d, a]);
    assert!(w.tabs_in(0).is_empty());
    assert_eq!(w.current_tab(0), None);
}

// parity: Workspace.MovingATabWithinItsWindowReordersIt
#[test]
fn moving_a_tab_within_its_window_reorders_it() {
    let mut w = Workspace::new();
    let a = w.add("a.ass");
    let b = w.add("b.ass");
    let c = w.add("c.ass");
    assert!(w.move_tab(a, 0, 2));
    assert_eq!(w.tabs(), vec![b, c, a]);
    assert_eq!(w.editing_target(), Some(a));
}

// parity: Workspace.AHiddenReferenceIsNoTabToMove
#[test]
fn a_hidden_reference_is_no_tab_to_move() {
    let mut w = Workspace::new();
    w.add("a.ass");
    let r = DocumentId(40);
    assert!(w.add_with_id(r, "reference.ass", true));
    assert!(!w.move_tab(r, 1, 0));
    assert_eq!(w.window(r), Some(0));
}
