#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{
    CommandRefusal, DocumentSession, Selection, SubtitleDocument, group_members, group_owners,
};
use hikari_grid_core::{
    InsertWhere, SortKey, copy_group, delete_lines, duplicate_lines, insert_line, make_groups,
    remove_group, rename_group, select_group, sort_lines, swap_lines, toggle_group,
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
