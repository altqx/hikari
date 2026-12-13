use std::collections::BTreeSet;

use hikari_document::{
    Command, CommandRefusal, DocumentSession, Line, LineId, Selection, SharedLine,
    SubtitleDocument, SubtitleFormat,
};

pub fn add_lyrics_lines(
    session: &mut DocumentSession,
    lyrics: &SubtitleDocument,
    style: &[u8],
) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass || lyrics.lines().next().is_none() {
        return Err(CommandRefusal::Invalid);
    }
    let added: Vec<SharedLine> = lyrics
        .lines()
        .map(|line| {
            SharedLine::new(Line {
                start: line.start.clone(),
                end: line.end.clone(),
                style: style.to_vec(),
                actor: line.actor.clone(),
                text: line.text.clone(),
                ..Line::default()
            })
        })
        .collect();
    let mut ids: Vec<LineId> = Vec::with_capacity(added.len());
    let revision = session.revision();
    session.run(Command {
        name: b"Import lyrics".to_vec(),
        expected_revision: revision,
        touches: BTreeSet::new(),
        keep_groups: false,
        apply: |doc: &mut SubtitleDocument| {
            ids.clear();
            for line in &added {
                let Some(id) = doc.append_line(line) else {
                    return false;
                };
                ids.push(id);
            }
            true
        },
    })?;
    let first = ids[0];
    let selected: BTreeSet<LineId> = ids.into_iter().collect();
    session.set_selection(Selection {
        active: Some(first),
        anchor: Some(first),
        extent: Some(first),
        selected,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;

    #[derive(Debug, PartialEq, Eq)]
    struct Row {
        start: i64,
        style: Vec<u8>,
        text: Vec<u8>,
    }

    fn rows(session: &DocumentSession) -> Vec<Row> {
        session
            .document()
            .lines()
            .map(|l| Row {
                start: l.start.value.microseconds() / 1000,
                style: l.style.clone(),
                text: l.text.clone(),
            })
            .collect()
    }

    const OPEN: &str = "\
[Script Info]
Title: Mine

[Events]
Dialogue: 0,0:00:30.00,0:00:31.00,Default,,0,0,0,,mine
";

    const LYRICS_ASS: &str = "\
[Script Info]
Title: Other

[Events]
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k50}la {\\k150}la
Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,end
";

    // parity: LyricsInsert.LinesGoAfterTheLastLineInOneStepAndAreSelected
    #[test]
    fn lines_go_after_the_last_line_in_one_step_and_are_selected() {
        let mut session = DocumentSession::new(
            SubtitleDocument::new(load_ass(OPEN.as_bytes()).document),
            false,
        );
        let steps = session.history_size();
        let lyrics = SubtitleDocument::new(load_ass(LYRICS_ASS.as_bytes()).document);
        add_lyrics_lines(&mut session, &lyrics, b"Romaji").expect("add lyrics");
        assert_eq!(
            rows(&session),
            vec![
                Row {
                    start: 30_000,
                    style: b"Default".to_vec(),
                    text: b"mine".to_vec(),
                },
                Row {
                    start: 1000,
                    style: b"Romaji".to_vec(),
                    text: b"{\\k50}la {\\k150}la".to_vec(),
                },
                Row {
                    start: 3000,
                    style: b"Romaji".to_vec(),
                    text: b"end".to_vec(),
                },
            ]
        );
        assert_eq!(session.history_size(), steps + 1);
        assert_eq!(
            session.history_steps().last().map(|s| s.name.as_slice()),
            Some(b"Import lyrics".as_slice())
        );
        assert_eq!(
            session.document().script_info(b"Title"),
            Some(b"Mine".as_slice())
        );
        let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        assert_eq!(session.selection().active, Some(lines[1]));
        assert_eq!(
            session.selection().selected,
            BTreeSet::from([lines[1], lines[2]])
        );
        assert!(session.undo());
        assert_eq!(
            rows(&session),
            vec![Row {
                start: 30_000,
                style: b"Default".to_vec(),
                text: b"mine".to_vec(),
            }]
        );
    }

    // parity: LyricsInsert.OnlyAnAssDocumentTakesThem
    #[test]
    fn only_an_ass_document_takes_them() {
        let mut srt_doc = SubtitleDocument::new(load_ass(OPEN.as_bytes()).document);
        srt_doc.set_format(SubtitleFormat::Srt);
        let mut session = DocumentSession::new(srt_doc, false);
        let lyrics = SubtitleDocument::new(load_ass(LYRICS_ASS.as_bytes()).document);
        let refused = add_lyrics_lines(&mut session, &lyrics, b"Default");
        assert_eq!(refused, Err(CommandRefusal::Invalid));
    }
}
