use std::collections::BTreeSet;

use hikari_ass::{KaraokeProblem, LISTED_PROBLEMS, check_karaoke};
use hikari_document::{DocumentSession, LineId, Selection, SharedLine};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaraokeCheckRow {
    pub document_id: u64,
    pub line_id: LineId,
    pub number: usize,
    pub problem: KaraokeProblem,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaraokeCheckReport {
    pub rows: Vec<KaraokeCheckRow>,
    pub unlisted: usize,
}

pub fn check_session_karaoke(document_id: u64, session: &DocumentSession) -> KaraokeCheckReport {
    let checked = if let Some(draft_line) = session.draft_record() {
        let mut doc = session.document().clone();
        let _ = doc.replace_line(SharedLine::new(draft_line));
        check_karaoke(&doc, LISTED_PROBLEMS)
    } else {
        check_karaoke(session.document(), LISTED_PROBLEMS)
    };
    let rows = checked
        .problems
        .into_iter()
        .map(|problem| KaraokeCheckRow {
            document_id,
            line_id: problem.line,
            number: problem.row + 1,
            problem,
        })
        .collect();
    KaraokeCheckReport {
        rows,
        unlisted: checked.unlisted,
    }
}

pub fn show_karaoke_line(
    active_document_id: u64,
    session: &mut DocumentSession,
    document_id: u64,
    line_id: LineId,
) -> bool {
    if document_id != active_document_id {
        return false;
    }
    if session.document().line(line_id).is_none() {
        return false;
    }
    if session.draft_line().is_some() && session.draft_problem().is_some() {
        return false;
    }
    if session.draft_line().is_some() && !session.commit_draft() {
        return false;
    }
    let mut selected = BTreeSet::new();
    selected.insert(line_id);
    session.set_selection(Selection {
        active: Some(line_id),
        selected,
        anchor: Some(line_id),
        extent: None,
    });
    true
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::{DraftChange, SubtitleDocument};

    use super::*;

    #[test]
    fn karaoke_check_overlays_draft_without_mutating_document() {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ka{\\k50}ra\n\
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\k50}o{\\k50}ke\n";
        let mut session = DocumentSession::new(
            SubtitleDocument::new(load_ass(ass.as_bytes()).document),
            false,
        );
        let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        assert!(check_session_karaoke(1, &session).rows.is_empty());

        let bad_draft = DraftChange {
            text: Some(b"{\\k10}ka{\\k10}ra".to_vec()),
            ..DraftChange::default()
        };
        assert!(session.edit_draft(ids[0], &bad_draft));
        let report = check_session_karaoke(1, &session);
        assert_eq!(report.rows.len(), 1);
        assert_eq!(report.rows[0].line_id, ids[0]);
        assert_eq!(report.rows[0].number, 1);
        assert_eq!(
            session.document().line(ids[0]).expect("line").text,
            b"{\\k50}ka{\\k50}ra"
        );

        assert!(!show_karaoke_line(1, &mut session, 2, ids[1]));
        assert!(show_karaoke_line(1, &mut session, 1, ids[1]));
        assert_eq!(session.selection().active, Some(ids[1]));
    }
}
