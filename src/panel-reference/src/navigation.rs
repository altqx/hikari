use hikari_document::{DocumentId, DocumentSession, LineId, SubtitleDocument};
use hikari_tools::reference_navigation::{LinkedMatch, Occurrence, seek_occurrences};

use crate::comparison::ReferenceComparison;

/// What the linked reference follows: the editing target with its active line, and the reference.
pub struct LinkedSource<'a> {
    pub target: Option<(DocumentId, &'a DocumentSession)>,
    pub reference: Option<(DocumentId, &'a SubtitleDocument)>,
    pub comparison: Option<&'a dyn ReferenceComparison>,
}

/// What the app does after a navigation change.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NavigationStep {
    pub changed: bool,
    pub show_row: Option<usize>,
}

/// Independent or Linked navigation of the reference grid, following qt-final's Application.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReferenceNavigation {
    linked: bool,
    linked_match: LinkedMatch,
    linked_from: Option<(DocumentId, LineId)>,
    linked_reference: Option<DocumentId>,
}

impl ReferenceNavigation {
    pub fn linked(&self) -> bool {
        self.linked
    }

    pub fn linked_match(&self) -> &LinkedMatch {
        &self.linked_match
    }

    pub fn set_linked(&mut self, linked: bool, source: &LinkedSource<'_>) -> NavigationStep {
        self.linked = linked && source.reference.is_some();
        self.linked_from = None;
        if self.linked {
            let step = self.follow_editing_line(source, true);
            return NavigationStep {
                changed: true,
                ..step
            };
        }
        self.linked_match.clear();
        NavigationStep {
            changed: true,
            show_row: None,
        }
    }

    pub fn follow_editing_line(
        &mut self,
        source: &LinkedSource<'_>,
        force: bool,
    ) -> NavigationStep {
        let Some((reference, _)) = source.reference else {
            if !self.linked && !self.linked_match.active() {
                return NavigationStep::default();
            }
            *self = Self::default();
            return NavigationStep {
                changed: true,
                show_row: None,
            };
        };
        if !self.linked {
            return NavigationStep::default();
        }
        let Some((target, session)) = source.target else {
            return NavigationStep::default();
        };
        let Some(active) = session.selection().active else {
            return NavigationStep::default();
        };
        let from = (target, active);
        if !force && self.linked_from == Some(from) && self.linked_reference == Some(reference) {
            return NavigationStep::default();
        }
        self.linked_from = Some(from);
        self.linked_reference = Some(reference);
        self.seek(source)
    }

    fn seek(&mut self, source: &LinkedSource<'_>) -> NavigationStep {
        let (Some((target, session)), Some((reference, reference_document))) =
            (source.target, source.reference)
        else {
            return NavigationStep::default();
        };
        let document = session.document();
        let Some(row) = session
            .selection()
            .active
            .and_then(|line| document.row(line))
        else {
            return NavigationStep::default();
        };
        match source
            .comparison
            .and_then(|c| Some((c, c.partner(target)?)))
        {
            Some((_, partner)) if partner != reference => {
                self.linked_match.clear();
                return NavigationStep {
                    changed: true,
                    show_row: None,
                };
            }
            Some((comparison, _)) => {
                let paired: Vec<Occurrence> = comparison
                    .matched_row(target, row)
                    .map(|row| Occurrence { row, length: 1 })
                    .into_iter()
                    .collect();
                self.linked_match.set(&paired);
            }
            None => {
                let Some(line) = document.lines().nth(row) else {
                    return NavigationStep::default();
                };
                self.linked_match
                    .set(&seek_occurrences(reference_document, document, line));
            }
        }
        NavigationStep {
            changed: true,
            show_row: self.linked_match.current().map(|o| o.row),
        }
    }

    pub fn step_match(&mut self, delta: isize) -> NavigationStep {
        if !self.linked || !self.linked_match.step(delta) {
            return NavigationStep::default();
        }
        NavigationStep {
            changed: true,
            show_row: self.linked_match.current().map(|o| o.row),
        }
    }

    pub fn nearest_line(&self) -> Option<usize> {
        if !self.linked || !self.linked_match.no_match() {
            return None;
        }
        self.linked_match.nearest()
    }

    pub fn choose(&mut self, row: usize) -> bool {
        self.linked && self.linked_match.choose(row)
    }

    /// Marks the reference as shown by "Show preview": linked, following the editing line afresh.
    pub fn link_for_preview(&mut self) {
        self.linked = true;
        self.linked_from = None;
    }

    /// qt-final's comparedReferenceRow: the reference row matched to the editing grid's `document_row`.
    pub fn compared_reference_row(
        &self,
        source: &LinkedSource<'_>,
        document_row: usize,
    ) -> Option<usize> {
        let (target, _) = source.target?;
        let (reference, _) = source.reference?;
        let comparison = source.comparison?;
        if !self.linked || comparison.partner(target) != Some(reference) {
            return None;
        }
        comparison.matched_row(target, document_row)
    }
}

#[cfg(test)]
mod tests {
    use hikari_ass::{load_ass, load_srt};
    use hikari_document::Selection;
    use hikari_grid_core::LineComparison;
    use hikari_hss_session::open_hss;

    use super::*;

    const HEADER: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    fn session(events: &[(&str, &str)]) -> DocumentSession {
        let mut text = HEADER.to_owned();
        for (start, end) in events {
            text.push_str(&format!("Dialogue: 0,{start},{end},Default,,0,0,0,,x\n"));
        }
        DocumentSession::from_loaded(load_ass(text.as_bytes()))
    }

    fn select_row(session: &mut DocumentSession, row: usize) {
        let line = session.document().lines().nth(row).unwrap().id;
        session.set_selection(Selection::single(line));
    }

    #[test]
    fn lines_that_touch_match_at_the_coarser_precision_of_the_two_files() {
        let ass = |cut: &str| session(&[("0:01:12.00", cut), (cut, "0:01:16.00")]);
        let srt = |cut: &str| {
            let text = format!(
                "1\n00:01:12,000 --> 00:01:{cut}\na\n\n2\n00:01:{cut} --> 00:01:16,000\nb\n"
            );
            DocumentSession::from_loaded(load_srt(text.as_bytes()))
        };
        let hss = |cut: &str| {
            let text = format!(
                "HikariSub Source 1\nseed: q4m7d2xa\n\n[style Default]\nfont: 48 Arial\n\n\
                 @k3m5x2qa 72 {cut}\nstyle: Default\n> a\n\n@k3m5x2qb {cut} 76\nstyle: Default\n> b\n"
            );
            DocumentSession::from_loaded(open_hss(text.as_bytes(), None))
        };
        for (case, reference, mut editing, row, matched) in [
            (".ass cut", srt("14,417"), ass("0:01:14.41"), 1, (1, 1)),
            (".ass rounded", srt("14,417"), ass("0:01:14.42"), 0, (0, 1)),
            (".srt edited", ass("0:01:14.42"), srt("14,417"), 1, (1, 1)),
            (".hss, .ass", hss("74.417"), ass("0:01:14.41"), 1, (1, 1)),
            (".hss, .srt", srt("14,420"), hss("74.417"), 1, (0, 2)),
        ] {
            select_row(&mut editing, row);
            let mut navigation = ReferenceNavigation::default();
            navigation.set_linked(
                true,
                &LinkedSource {
                    target: Some((DocumentId(1), &editing)),
                    reference: Some((DocumentId(2), reference.document())),
                    comparison: None,
                },
            );
            let (row, length) = matched;
            assert_eq!(
                navigation.linked_match().candidates(),
                [Occurrence { row, length }],
                "{case}"
            );
        }
    }

    struct Paired(Vec<LineComparison>);

    impl ReferenceComparison for Paired {
        fn partner(&self, target: DocumentId) -> Option<DocumentId> {
            (target == DocumentId(1)).then_some(DocumentId(2))
        }
        fn table(&self, document: DocumentId) -> Option<&[LineComparison]> {
            (document == DocumentId(1)).then_some(self.0.as_slice())
        }
    }

    #[test]
    fn linked_navigation_follows_the_editing_line_by_time_or_by_comparison() {
        let reference = session(&[
            ("0:00:01.00", "0:00:02.00"),
            ("0:00:05.00", "0:00:06.00"),
            ("0:00:09.00", "0:00:10.00"),
            ("0:00:05.00", "0:00:06.00"),
        ]);
        let mut editing = session(&[("0:00:05.00", "0:00:06.00"), ("0:00:07.00", "0:00:07.50")]);
        select_row(&mut editing, 0);
        let target = DocumentId(1);
        let mut nav = ReferenceNavigation::default();
        fn linked<'a>(
            editing: &'a DocumentSession,
            reference: &'a DocumentSession,
            comparison: Option<&'a dyn ReferenceComparison>,
        ) -> LinkedSource<'a> {
            LinkedSource {
                target: Some((DocumentId(1), editing)),
                reference: Some((DocumentId(2), reference.document())),
                comparison,
            }
        }

        let step = nav.set_linked(true, &linked(&editing, &reference, None));
        assert_eq!(step.show_row, Some(1));
        assert_eq!(
            (nav.linked_match().index(), nav.linked_match().count()),
            (0, 2)
        );
        assert_eq!(nav.step_match(1).show_row, Some(3));
        assert!(!nav.step_match(1).changed);
        assert_eq!(nav.step_match(-1).show_row, Some(1));
        assert!(
            !nav.follow_editing_line(&linked(&editing, &reference, None), false)
                .changed
        );

        select_row(&mut editing, 1);
        let step = nav.follow_editing_line(&linked(&editing, &reference, None), false);
        assert!(step.changed && step.show_row.is_none());
        assert!(nav.linked_match().no_match());
        assert!(nav.nearest_line().is_some());

        let paired = Paired(vec![
            LineComparison {
                matched_row: Some(3),
                ..LineComparison::default()
            },
            LineComparison::default(),
        ]);
        select_row(&mut editing, 0);
        let step = nav.follow_editing_line(&linked(&editing, &reference, Some(&paired)), true);
        assert_eq!(step.show_row, Some(3));
        assert_eq!(
            nav.compared_reference_row(&linked(&editing, &reference, Some(&paired)), 0),
            Some(3)
        );
        assert_eq!(
            nav.compared_reference_row(&linked(&editing, &reference, Some(&paired)), 1),
            None
        );

        nav.set_linked(false, &linked(&editing, &reference, None));
        assert!(!nav.linked_match().active());
        assert_eq!(
            nav.compared_reference_row(&linked(&editing, &reference, Some(&paired)), 0),
            None
        );

        let gone = LinkedSource {
            target: Some((target, &editing)),
            reference: None,
            comparison: None,
        };
        let step = nav.set_linked(true, &gone);
        assert!(step.show_row.is_none() && !nav.linked());
    }
}
