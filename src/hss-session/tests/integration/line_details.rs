use crate::{MemoryIncludes, encode, open};
use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::split::split_at_cursor;
use hikari_grid_core::{
    JoinKind, LegacyTimebase, PasteConversion, SplitTimes, copy_rows, copy_rows_extradata,
    join_lines, paste_rows, set_line_details,
};
use hikari_subtitle::{DetailsChange, LineDetails, LineId, LineStatus};
use std::collections::HashMap;

const EPISODE: &str = "HikariSub Source 1
seed: q4m7d2xa
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
actor: Phil
> Hello there

@x2b6t7mq 3 4
style: Default
> Bye
";

const OP: &str = "HikariSub Source 1
seed: b2b3c4d5

@b2b3c4d5 5 6
style: Default
> La la
";

fn select(session: &mut DocumentSession, rows: &[usize]) {
    let ids = line_ids(session.document());
    session.set_selection(Selection {
        active: Some(ids[rows[0]]),
        selected: rows.iter().map(|&row| ids[row]).collect(),
        ..Selection::default()
    });
}

fn line_ids(document: &SubtitleDocument) -> Vec<LineId> {
    document.lines().map(|line| line.id).collect()
}

fn details(document: &SubtitleDocument) -> Vec<LineDetails> {
    let lines = document.lines();
    lines
        .map(|line| LineDetails::clone(&line.details))
        .collect()
}

fn saved(session: &DocumentSession) -> Vec<u8> {
    encode(session.document()).expect("the file saves").bytes
}

#[test]
fn set_details_survive_save_undo_paste_split_and_join() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let reopened = |bytes: &[u8]| open(std::str::from_utf8(bytes).unwrap(), &includes);
    let mut session = DocumentSession::new(open(EPISODE, &includes), false);
    let own: Vec<usize> = (session.document().lines().enumerate())
        .filter(|(_, line)| session.line_lock(line.id).is_none())
        .map(|(row, _)| row)
        .collect();
    let included = (0..3).find(|row| !own.contains(row)).unwrap();
    let set = LineDetails {
        speaker: Some("Narrator".to_owned()),
        status: Some(LineStatus::Edited),
        forced: true,
        sound: true,
    };
    let change = DetailsChange {
        status: Some(set.status),
        forced: Some(true),
        sound: Some(true),
        ..DetailsChange::speaker("Narrator\n")
    };

    select(&mut session, &[own[0], own[1], included]);
    set_line_details(&mut session, &change, None).expect("the own Lines take it");
    let mut wanted = vec![LineDetails::default(); 3];
    wanted[own[0]] = set.clone();
    wanted[own[1]] = set.clone();
    assert_eq!(
        details(session.document()),
        wanted,
        "an included Line keeps its own"
    );
    let bytes = saved(&session);
    assert_eq!(details(&reopened(&bytes)), wanted);
    assert!(session.undo(), "both Lines are one step");
    assert_eq!(saved(&session), EPISODE.as_bytes());
    assert!(session.redo());
    assert_eq!(saved(&session), bytes);

    select(&mut session, &[own[0]]);
    let (rows, extra) = (copy_rows(&session), copy_rows_extradata(&session));
    let conversion = PasteConversion::default();
    paste_rows(&mut session, &rows, None, &conversion, &extra).expect("it pastes");
    let with_copy = details(&reopened(&saved(&session)));
    assert_eq!(with_copy.iter().filter(|held| **held == set).count(), 3);

    let mut ass = DocumentSession::new(
        SubtitleDocument::new(
            load_ass(b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n").document,
        ),
        false,
    );
    select(&mut ass, &[0]);
    paste_rows(&mut ass, &rows, None, &conversion, &extra).expect("it pastes");
    let pasted = ass.document().lines().next().unwrap();
    assert!(pasted.details.is_empty() && pasted.extra().is_empty());

    assert!(session.undo());
    let first = line_ids(session.document())[own[0]];
    let timebase = LegacyTimebase::default();
    split_at_cursor(&mut session, first, 5, SplitTimes::Keep, &timebase, 0).expect("it splits");
    let split = details(&reopened(&saved(&session)));
    assert_eq!(split.iter().filter(|held| **held == set).count(), 3);
    select(&mut session, &[own[0]]);
    join_lines(&mut session, JoinKind::WithNext, None).expect("it joins");
    assert_eq!(details(&reopened(&saved(&session))), wanted);
}

#[test]
fn a_karaoke_line_beside_the_changed_ones_stays_as_it_was() {
    let sung = "\n[karaoke r6m2q4za] 5 7\nstyle: Default\n~ 0 a\n~ 50 shi\n";
    let file = format!("{}{sung}", EPISODE.replace("include: op.hss\n", ""));
    let includes = MemoryIncludes(HashMap::new());
    let mut session = DocumentSession::new(open(&file, &includes), false);
    let wanted = LineDetails {
        forced: true,
        ..LineDetails::default()
    };
    let change = DetailsChange {
        forced: Some(true),
        ..DetailsChange::default()
    };

    select(&mut session, &[2]);
    assert!(set_line_details(&mut session, &change, None).is_err());
    assert_eq!(saved(&session), file.as_bytes());
    select(&mut session, &[0, 2]);
    set_line_details(&mut session, &change, None).expect("the other Line takes it");
    let bytes = saved(&session);
    let expected = [wanted, LineDetails::default(), LineDetails::default()];
    assert_eq!(details(session.document()), expected);
    let reopened = open(std::str::from_utf8(&bytes).unwrap(), &includes);
    assert_eq!(details(&reopened), expected);
    assert!(String::from_utf8(bytes).unwrap().ends_with(sung));
}
