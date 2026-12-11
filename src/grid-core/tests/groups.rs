#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{
    CommandRefusal, DocumentSession, Selection, SubtitleDocument, group_contents, group_members,
    group_owners,
};
use hikari_grid_core::{
    InsertWhere, SortKey, add_lines_to_group, can_move_lines, copy_group, delete_lines,
    duplicate_lines, insert_line, make_groups, move_lines, remove_group, rename_group,
    select_group, sort_lines, swap_lines, toggle_group,
};
use hikari_subtitle::{GroupMarker, LineId, LineVisibility};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

const GROUPED: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,G
Dialogue: 0,0:00:03.00,0:00:04.00,Default,[tree_opened],0,0,0,,m1
Dialogue: 0,0:00:05.00,0:00:06.00,Default,[tree_opened],0,0,0,,m2
Dialogue: 0,0:00:00.50,0:00:07.00,Default,,0,0,0,,z
";

const NESTED: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,S
Dialogue: 0,0:00:03.00,0:00:04.00,Default,[tree_opened],0,0,0,,s1
Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_opened][tree_description],0,0,0,,C
Dialogue: 0,0:00:05.00,0:00:06.00,Default,[tree_opened][tree_opened],0,0,0,,c1
Dialogue: 0,0:00:07.00,0:00:08.00,Default,[tree_opened][tree_opened],0,0,0,,c2
Dialogue: 0,0:00:09.00,0:00:10.00,Default,[tree_opened],0,0,0,,s2
Dialogue: 0,0:00:11.00,0:00:12.00,Default,,0,0,0,,z
";

const NESTED_SHAPE: &str = "a S[D] s1[o] C[o][D] c1[o][o] c2[o][o] s2[o] z ";

fn shape(session: &DocumentSession) -> String {
    let marker = |g: GroupMarker| match g {
        GroupMarker::Description => "[D]",
        GroupMarker::Opened => "[o]",
        GroupMarker::Closed => "[c]",
        GroupMarker::None => "",
    };
    let mut out = String::new();
    for line in session.document().lines() {
        out.push_str(&String::from_utf8_lossy(&line.text));
        for &g in &line.outer_groups {
            out.push_str(marker(g));
        }
        out.push_str(marker(line.group));
        out.push_str(if line.visibility == LineVisibility::Hidden {
            "h "
        } else {
            " "
        });
    }
    out
}

fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

// parity: GroupsTest.OwnersFollowTheDescription
#[test]
fn owners_follow_the_description() {
    let session = DocumentSession::new(load(GROUPED), false);
    let (a, g, m1, m2) = (LineId(1), LineId(2), LineId(3), LineId(4));
    let owners = group_owners(session.document());
    assert_eq!(owners.get(&m1), Some(&Some(g)));
    assert_eq!(owners.get(&m2), Some(&Some(g)));
    assert!(!owners.contains_key(&a));
    assert_eq!(group_members(session.document(), g), vec![m1, m2]);
}

// parity: GroupsTest.CommandsThatKeepGroupsAreAllowed
#[test]
fn commands_that_keep_groups_are_allowed() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let (m1, m2) = (LineId(3), LineId(4));
    select(&mut session, &[m1], m1);
    duplicate_lines(&mut session, None, false).expect("dup");
    assert_eq!(shape(&session), "a G[D] m1[o] m1[o] m2[o] z ");
    select(&mut session, &[m2], m2);
    insert_line(&mut session, InsertWhere::After, None, None).expect("ins");
    delete_lines(&mut session).expect("del");
    assert_eq!(shape(&session), "a G[D] m1[o] m1[o] m2[o] z ");
}

// parity: GroupsTest.AGroupBreakIsRefusedBeforeAnythingChanges
#[test]
fn a_group_break_is_refused_before_anything_changes() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let (g, m2, z) = (LineId(2), LineId(4), LineId(5));
    let steps = session.history_size();
    let revision = session.revision();
    assert_eq!(
        sort_lines(&mut session, SortKey::Start, false, None).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    assert!(!session.last_group_break().is_empty());
    select(&mut session, &[g], g);
    assert_eq!(
        delete_lines(&mut session).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    select(&mut session, &[m2, z], m2);
    assert_eq!(
        swap_lines(&mut session).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    assert_eq!(session.history_size(), steps);
    assert_eq!(session.revision(), revision);
    assert_eq!(shape(&session), "a G[D] m1[o] m2[o] z ");
}

// parity: GroupsTest.MakeGroupsClosesTheMembersBehindADescription
#[test]
fn make_groups_closes_the_members_behind_a_description() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let a = LineId(1);
    select(&mut session, &[a], a);
    make_groups(&mut session, None).expect("make group");
    assert_eq!(session.history_steps().last().unwrap().name, b"Adding tree");
    assert_eq!(shape(&session), "[D] a[c]h G[D] m1[o] m2[o] z ");
    assert_eq!(
        Some(common::line_at(session.document(), 0).id),
        session.selection().active
    );
    assert!(common::line_at(session.document(), 0).comment);
}

// parity: GroupsTest.MakingAGroupAcrossAHiddenOrdinaryLineIsRefused
#[test]
fn making_a_group_across_a_hidden_ordinary_line_is_refused() {
    let mut hidden = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,[hidden],0,0,0,,X\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,B\n",
        ),
        false,
    );
    hidden.set_selection(Selection {
        active: Some(LineId(1)),
        selected: BTreeSet::from([LineId(1), LineId(3)]),
        anchor: None,
        extent: None,
    });
    assert_eq!(
        make_groups(&mut hidden, None).unwrap_err(),
        CommandRefusal::GroupBreak
    );
}

// parity: GroupsTest.ToggleRenameSelectAndRemove
#[test]
fn toggle_rename_select_and_remove() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let (g, m1, m2) = (LineId(2), LineId(3), LineId(4));
    toggle_group(&mut session, g).expect("close");
    assert_eq!(shape(&session), "a G[D] m1[c]h m2[c]h z ");
    toggle_group(&mut session, g).expect("open");
    assert_eq!(shape(&session), "a G[D] m1[o] m2[o] z ");
    rename_group(&mut session, g, b"Signs".to_vec()).expect("rename");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Setting tree description"
    );
    assert!(rename_group(&mut session, g, Vec::new()).is_err());
    toggle_group(&mut session, g).expect("close 2");
    select_group(&mut session, g).expect("select group");
    assert_eq!(session.selection().selected, BTreeSet::from([m1, m2]));
    assert_eq!(shape(&session), "a Signs[D] m1[o] m2[o] z ");
    remove_group(&mut session, g).expect("remove");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Removing tree"
    );
    assert_eq!(shape(&session), "a m1 m2 z ");
    assert!(session.undo());
    assert_eq!(shape(&session), "a Signs[D] m1[o] m2[o] z ");
}

// parity: GroupsTest.AddLinesMovesThemIntoTheGroup
#[test]
fn add_lines_moves_them_into_the_group() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let (a, g, z) = (LineId(1), LineId(2), LineId(5));
    select(&mut session, &[a, z], a);
    add_lines_to_group(&mut session, g).expect("add a,z");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Adding line to tree"
    );
    assert_eq!(shape(&session), "G[D] a[o] m1[o] m2[o] z[o] ");

    let mut closed = DocumentSession::new(load(GROUPED), false);
    toggle_group(&mut closed, g).expect("close");
    select(&mut closed, &[z], z);
    add_lines_to_group(&mut closed, g).expect("add z to closed");
    assert_eq!(shape(&closed), "a G[D] m1[c]h m2[c]h z[c]h ");
}

// parity: GroupsTest.CopyTakesTheDescriptionAndMembers
#[test]
fn copy_takes_the_description_and_members() {
    let session = DocumentSession::new(load(GROUPED), false);
    let g = LineId(2);
    assert_eq!(
        copy_group(&session, g),
        b"Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,G\r\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,Default,[tree_opened],0,0,0,,m1\r\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,Default,[tree_opened],0,0,0,,m2\r\n"
    );
}

// parity: GroupsTest.GroupsSurviveSaveAndReopen
#[test]
fn groups_survive_save_and_reopen() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let a = LineId(1);
    select(&mut session, &[a], a);
    make_groups(&mut session, None).expect("make");
    let desc_id = common::line_at(session.document(), 0).id;
    rename_group(&mut session, desc_id, b"New".to_vec()).expect("rename");
    let bytes = common::encode(session.document());
    let reopened = DocumentSession::new(SubtitleDocument::new(load_ass(&bytes).document), false);
    assert_eq!(shape(&reopened), shape(&session));
    assert_eq!(shape(&reopened), "New[D] a[c]h G[D] m1[o] m2[o] z ");
}

// parity: NestedTest.AGroupIsItsDescriptionAndTheDeeperRunAfterIt
#[test]
fn a_group_is_its_description_and_the_deeper_run_after_it() {
    let session = DocumentSession::new(load(NESTED), false);
    let (s, s1, c, c1, c2, s2, z) = (
        LineId(2),
        LineId(3),
        LineId(4),
        LineId(5),
        LineId(6),
        LineId(7),
        LineId(8),
    );
    assert_eq!(shape(&session), NESTED_SHAPE);
    let owners = group_owners(session.document());
    assert_eq!(owners.get(&s1), Some(&Some(s)));
    assert_eq!(owners.get(&c), Some(&Some(s)));
    assert_eq!(owners.get(&c1), Some(&Some(c)));
    assert_eq!(owners.get(&s2), Some(&Some(s)));
    assert!(!owners.contains_key(&z));
    assert_eq!(group_members(session.document(), s), vec![s1, c, s2]);
    assert_eq!(
        group_contents(session.document(), s),
        vec![s1, c, c1, c2, s2]
    );
    assert_eq!(group_contents(session.document(), c), vec![c1, c2]);
}

// parity: NestedTest.ClosingAGroupHidesEverythingInsideAndInnerGroupsKeepTheirState
#[test]
fn closing_a_group_hides_everything_inside_and_inner_groups_keep_their_state() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (s, c) = (LineId(2), LineId(4));
    toggle_group(&mut session, c).expect("close C");
    assert_eq!(
        shape(&session),
        "a S[D] s1[o] C[o][D] c1[o][c]h c2[o][c]h s2[o] z "
    );
    toggle_group(&mut session, s).expect("close S");
    assert_eq!(
        shape(&session),
        "a S[D] s1[c]h C[c][D]h c1[c][c]h c2[c][c]h s2[c]h z "
    );
    toggle_group(&mut session, s).expect("open S");
    assert_eq!(
        shape(&session),
        "a S[D] s1[o] C[o][D] c1[o][c]h c2[o][c]h s2[o] z "
    );
}

// parity: NestedTest.SelectingAGroupOpensItAndSelectsEverythingInside
#[test]
fn selecting_a_group_opens_it_and_selects_everything_inside() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (s, s1, c, c1, c2, s2) = (
        LineId(2),
        LineId(3),
        LineId(4),
        LineId(5),
        LineId(6),
        LineId(7),
    );
    toggle_group(&mut session, c).expect("close C");
    toggle_group(&mut session, s).expect("close S");
    select_group(&mut session, s).expect("select S");
    assert_eq!(
        session.selection().selected,
        BTreeSet::from([s1, c, c1, c2, s2])
    );
    assert_eq!(
        shape(&session),
        "a S[D] s1[o] C[o][D] c1[o][c]h c2[o][c]h s2[o] z "
    );
}

// parity: GroupsTest.MovingPassesAGroupAsAWholeAndAMemberMovesItsGroup
#[test]
fn moving_passes_a_group_as_a_whole_and_a_member_moves_its_group() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let (a, m1, z) = (LineId(1), LineId(3), LineId(5));
    select(&mut session, &[z], z);
    move_lines(&mut session, true, None).expect("move z up");
    assert_eq!(shape(&session), "a z G[D] m1[o] m2[o] ");
    select(&mut session, &[m1], m1);
    move_lines(&mut session, true, None).expect("move m1 up");
    assert_eq!(shape(&session), "a G[D] m1[o] m2[o] z ");
    move_lines(&mut session, true, None).expect("move m1 up again");
    assert_eq!(shape(&session), "G[D] m1[o] m2[o] a z ");
    assert_eq!(session.selection().selected, BTreeSet::from([m1]));
    assert_eq!(session.selection().active, Some(m1));
    assert!(!can_move_lines(&session, true, None));
    select(&mut session, &[a], a);
    move_lines(&mut session, true, None).expect("move a up");
    assert_eq!(shape(&session), "a G[D] m1[o] m2[o] z ");
    assert!(session.last_group_break().is_empty());
}

// parity: GroupsTest.AClosedGroupMovesWithItsHiddenMembers
#[test]
fn a_closed_group_moves_with_its_hidden_members() {
    let mut session = DocumentSession::new(load(GROUPED), false);
    let (g, m1, m2) = (LineId(2), LineId(3), LineId(4));
    toggle_group(&mut session, g).expect("close");
    select(&mut session, &[g], g);
    let vis = |id: LineId| id != m1 && id != m2;
    move_lines(&mut session, false, Some(&vis)).expect("move closed down");
    assert_eq!(shape(&session), "a z G[D] m1[c]h m2[c]h ");
    assert!(session.undo());
    assert_eq!(shape(&session), "a G[D] m1[c]h m2[c]h z ");
}

// parity: NestedTest.AnInnerGroupMovesAmongItsGroupsMembersAndStopsAtItsEdge
#[test]
fn an_inner_group_moves_among_its_groups_members_and_stops_at_its_edge() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (c, c1) = (LineId(4), LineId(5));
    select(&mut session, &[c1], c1);
    move_lines(&mut session, true, None).expect("move inner up");
    assert_eq!(
        shape(&session),
        "a S[D] C[o][D] c1[o][o] c2[o][o] s1[o] s2[o] z "
    );
    assert!(!can_move_lines(&session, true, None));
    assert!(move_lines(&mut session, true, None).is_err());
    select(&mut session, &[c], c);
    move_lines(&mut session, false, None).expect("move inner down 1");
    move_lines(&mut session, false, None).expect("move inner down 2");
    assert_eq!(
        shape(&session),
        "a S[D] s1[o] s2[o] C[o][D] c1[o][o] c2[o][o] z "
    );
    assert!(!can_move_lines(&session, false, None));
}

// parity: NestedTest.ASelectedOuterGroupTakesTheInnerOneAlong
#[test]
fn a_selected_outer_group_takes_the_inner_one_along() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (s, s1, c1) = (LineId(2), LineId(3), LineId(5));
    select_group(&mut session, s).expect("select S");
    move_lines(&mut session, false, None).expect("move S down");
    assert_eq!(
        shape(&session),
        "a z S[D] s1[o] C[o][D] c1[o][o] c2[o][o] s2[o] "
    );
    select(&mut session, &[s1, c1], c1);
    move_lines(&mut session, true, None).expect("move S up");
    assert_eq!(shape(&session), NESTED_SHAPE);
}

// parity: NestedTest.MakingAGroupInsideAGroupNestsIt
#[test]
fn making_a_group_inside_a_group_nests_it() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let s1 = LineId(3);
    select(&mut session, &[s1], s1);
    make_groups(&mut session, None).expect("make nested");
    assert_eq!(
        shape(&session),
        "a S[D] [o][D] s1[o][c]h C[o][D] c1[o][o] c2[o][o] s2[o] z "
    );
    assert!(session.last_group_break().is_empty());
}

// parity: NestedTest.MakingAGroupAroundWholeGroupsNestsThem
#[test]
fn making_a_group_around_whole_groups_nests_them() {
    let mut flat = DocumentSession::new(load(GROUPED), false);
    toggle_group(&mut flat, LineId(2)).expect("close G");
    select(&mut flat, &[LineId(1), LineId(2)], LineId(1));
    make_groups(&mut flat, None).expect("make around closed G");
    assert_eq!(shape(&flat), "[D] a[c]h G[c][D]h m1[c][c]h m2[c][c]h z ");

    let mut session = DocumentSession::new(load(NESTED), false);
    let (s1, c, c1, c2, s2) = (LineId(3), LineId(4), LineId(5), LineId(6), LineId(7));
    select(&mut session, &[s1, c, c1, c2, s2], s1);
    make_groups(&mut session, None).expect("make around inner");
    assert_eq!(
        shape(&session),
        "a S[D] [o][D] s1[o][c]h C[o][c][D]h c1[o][c][o]h c2[o][c][o]h s2[o][c]h z "
    );
}

// parity: NestedTest.MakingAGroupThatCutsAGroupIsRefused
#[test]
fn making_a_group_that_cuts_a_group_is_refused() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (s1, c, c1, s2, z) = (LineId(3), LineId(4), LineId(5), LineId(7), LineId(8));
    let revision = session.revision();
    select(&mut session, &[s2, z], s2);
    assert_eq!(
        make_groups(&mut session, None).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    select(&mut session, &[s1, c, c1], s1);
    assert_eq!(
        make_groups(&mut session, None).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    assert_eq!(session.revision(), revision);
    assert_eq!(shape(&session), NESTED_SHAPE);
}

// parity: NestedTest.RemovingAGroupMovesWhatWasInsideUpOneLevel
#[test]
fn removing_a_group_moves_what_was_inside_up_one_level() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (s, c) = (LineId(2), LineId(4));
    toggle_group(&mut session, s).expect("close S");
    remove_group(&mut session, s).expect("remove S");
    assert_eq!(shape(&session), "a s1 C[D] c1[o] c2[o] s2 z ");
    assert!(session.undo());
    assert!(session.undo());
    remove_group(&mut session, c).expect("remove C");
    assert_eq!(shape(&session), "a S[D] s1[o] c1[o] c2[o] s2[o] z ");
}

// parity: NestedTest.AddingLinesWorksAtTheGroupsOwnLevel
#[test]
fn adding_lines_works_at_the_groups_own_level() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (s, c, s2, z) = (LineId(2), LineId(4), LineId(7), LineId(8));
    select(&mut session, &[s2], s2);
    add_lines_to_group(&mut session, c).expect("add s2 to C");
    assert_eq!(
        shape(&session),
        "a S[D] s1[o] C[o][D] c1[o][o] c2[o][o] s2[o][o] z "
    );
    assert!(session.undo());
    let revision = session.revision();
    select(&mut session, &[z], z);
    assert_eq!(
        add_lines_to_group(&mut session, c).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    select(&mut session, &[s], s);
    assert_eq!(
        add_lines_to_group(&mut session, c).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert_eq!(session.revision(), revision);
}

// parity: NestedTest.AddingASelectedGroupNestsItWhole
#[test]
fn adding_a_selected_group_nests_it_whole() {
    let mut two = DocumentSession::new(
        load(
            "[Events]\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,A\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened],0,0,0,,a1\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,B\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,[tree_closed],0,0,0,,b1\n",
        ),
        false,
    );
    select(&mut two, &[LineId(3)], LineId(3));
    add_lines_to_group(&mut two, LineId(1)).expect("nest B into A");
    assert_eq!(shape(&two), "A[D] a1[o] B[o][D] b1[o][c]h ");
}

// parity: NestedTest.StructuralEditsKeepEveryDepthContiguous
#[test]
fn structural_edits_keep_every_depth_contiguous() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let (c, c1, c2, s2) = (LineId(4), LineId(5), LineId(6), LineId(7));
    select(&mut session, &[c1], c1);
    duplicate_lines(&mut session, None, false).expect("dup c1");
    assert_eq!(
        shape(&session),
        "a S[D] s1[o] C[o][D] c1[o][o] c1[o][o] c2[o][o] s2[o] z "
    );
    assert!(session.undo());
    select(&mut session, &[c2, s2], c2);
    assert_eq!(
        swap_lines(&mut session).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    select(&mut session, &[c], c);
    assert_eq!(
        delete_lines(&mut session).unwrap_err(),
        CommandRefusal::GroupBreak
    );
    assert_eq!(shape(&session), NESTED_SHAPE);
}

// parity: NestedTest.CopyTakesEverythingInsideTheGroup
#[test]
fn copy_takes_everything_inside_the_group() {
    let session = DocumentSession::new(load(NESTED), false);
    let c = LineId(4);
    assert_eq!(
        copy_group(&session, c),
        b"Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_opened][tree_description],0,0,0,,C\r\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,Default,[tree_opened][tree_opened],0,0,0,,c1\r\n\
          Dialogue: 0,0:00:07.00,0:00:08.00,Default,[tree_opened][tree_opened],0,0,0,,c2\r\n"
    );
}

// parity: NestedTest.NestedGroupsSurviveSaveAndReopen
#[test]
fn nested_groups_survive_save_and_reopen() {
    let mut session = DocumentSession::new(load(NESTED), false);
    let c = LineId(4);
    toggle_group(&mut session, c).expect("close C");
    let bytes = common::encode(session.document());
    let text = String::from_utf8(bytes.clone()).expect("utf8");
    assert!(
        text.contains("Default,[tree_opened][tree_description],0,0,0,,C\n"),
        "{text}"
    );
    assert!(
        text.contains("Default,[tree_opened][tree_closed],0,0,0,,c1\n"),
        "{text}"
    );
    let reopened = DocumentSession::new(SubtitleDocument::new(load_ass(&bytes).document), false);
    assert_eq!(
        shape(&reopened),
        "a S[D] s1[o] C[o][D] c1[o][c]h c2[o][c]h s2[o] z "
    );
}
