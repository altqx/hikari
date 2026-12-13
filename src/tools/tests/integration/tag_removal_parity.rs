use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_tools::tag_removal::{
    TagCleanupOptions, TagFamilies, TagFamily, TagRemovalLines, remove_tags, tag_removal_changes,
};
use std::collections::BTreeSet;

const K_EVENTS: &str = "\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\blur2}A\n\
Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\blur2}B\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\blur2}C\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,D\n";

fn session_with(events: &str) -> DocumentSession {
    let data = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
         Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
         Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,\
         10,10,10,1\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    let doc = SubtitleDocument::new(load_ass(data.as_bytes()).document);
    DocumentSession::new(doc, false)
}

fn select_rows(session: &mut DocumentSession, rows: &[usize]) {
    let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
    let selected: BTreeSet<_> = rows.iter().map(|&r| ids[r - 1]).collect();
    let active = Some(ids[rows[0] - 1]);
    session.set_selection(Selection {
        active,
        selected,
        anchor: active,
        extent: None,
    });
}

fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn blur_only() -> TagCleanupOptions {
    TagCleanupOptions {
        families: TagFamilies::empty().with(TagFamily::Blur),
        ..TagCleanupOptions::default()
    }
}

// parity: TagRemoval.SelectedLinesIncludeComments
#[test]
fn selected_lines_include_comments() {
    let mut session = session_with(K_EVENTS);
    select_rows(&mut session, &[2, 3]);
    let changes = tag_removal_changes(&session, blur_only(), TagRemovalLines::Selected, None);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].row, 2);
    assert_eq!(changes[0].before, b"{\\blur2}B");
    assert_eq!(changes[0].after, b"B");
    assert_eq!(changes[1].row, 3);
}

// parity: TagRemoval.TheFileSkipsCommentsAsCleanTagsDoes
#[test]
fn the_file_skips_comments_as_clean_tags_does() {
    let mut session = session_with(K_EVENTS);
    select_rows(&mut session, &[4]);
    let steps = session.history_size();
    assert_eq!(
        remove_tags(&mut session, blur_only(), TagRemovalLines::File, None).unwrap(),
        2
    );
    assert_eq!(texts(&session), vec!["A", "{\\blur2}B", "C", "D"]);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(session.history_steps().last().unwrap().name, b"Remove tags");
}

// parity: TagRemoval.NothingToChangeIsRefused
#[test]
fn nothing_to_change_is_refused() {
    let mut session = session_with(K_EVENTS);
    select_rows(&mut session, &[4]);
    assert!(remove_tags(&mut session, blur_only(), TagRemovalLines::Selected, None).is_err());
}

// parity: TagRemoval.DeletesLinesLeftEmpty
#[test]
fn deletes_lines_left_empty() {
    let mut session = session_with(
        "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\blur2}\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\blur2}B\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,\n",
    );
    select_rows(&mut session, &[1, 2, 3]);
    let mut options = blur_only();
    options.delete_empty_lines = true;
    let changes = tag_removal_changes(&session, options, TagRemovalLines::Selected, None);
    assert_eq!(changes.len(), 3);
    assert!(changes[0].deleted);
    assert!(!changes[1].deleted);
    assert!(changes[2].deleted);
    assert_eq!(
        remove_tags(&mut session, options, TagRemovalLines::Selected, None).unwrap(),
        3
    );
    assert_eq!(texts(&session), vec!["B"]);
    let first = session.document().lines().next().unwrap().id;
    assert_eq!(session.selection().active, Some(first));
    assert_eq!(session.selection().selected, BTreeSet::from([first]));
}
