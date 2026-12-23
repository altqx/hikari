use gpui::{Context, Subscription};
use hikari_document::{SessionSerial, SharedLine};
use hikari_export::ExportFormat;
use hikari_shell::ShownLines;

use super::ExportDialogView;
use super::versions::MarkedLines;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Counted {
    session: SessionSerial,
    document: u64,
    grid_shows_it: bool,
    comments: bool,
}

/// How many lines All, Selected and Shown would write, counted again only after a change.
pub(super) struct LineCounts {
    counted: Option<Counted>,
    all: usize,
    shown: usize,
    marked: MarkedLines,
    _shown_lines_sub: Subscription,
}

impl LineCounts {
    pub(super) fn new(cx: &mut Context<ExportDialogView>) -> Self {
        Self {
            counted: None,
            all: 0,
            shown: 0,
            marked: MarkedLines::default(),
            _shown_lines_sub: cx.observe_global::<ShownLines>(|this, cx| {
                this.line_counts.counted = None;
                cx.notify();
            }),
        }
    }

    pub(super) fn marked(&self) -> &MarkedLines {
        &self.marked
    }
}

impl ExportDialogView {
    pub(super) fn count_lines(&mut self, cx: &mut Context<Self>) -> (usize, usize, usize) {
        let Some(entity) = self.target_session(cx) else {
            return (0, 0, 0);
        };
        let comments = self.format == ExportFormat::Ass;
        let writes = |line: &SharedLine| comments || !(line.comment || line.unparsed);
        let now = {
            let session = entity.read(cx).session();
            Counted {
                session: session.serial(),
                document: session.generations().document,
                grid_shows_it: self.document_id == self.workspace.read(cx).active_document(),
                comments,
            }
        };
        if self.line_counts.counted != Some(now) {
            self.take_shown_lines_while_active(cx);
            let (mut all, mut shown) = (0, 0);
            for line in entity
                .read(cx)
                .document()
                .lines()
                .filter(|line| writes(line))
            {
                all += 1;
                if (self.shown_lines.as_ref()).is_none_or(|lines| lines.contains(&line.id)) {
                    shown += 1;
                }
            }
            self.line_counts.marked = MarkedLines::of(entity.read(cx).document(), comments);
            self.line_counts.counted = Some(now);
            (self.line_counts.all, self.line_counts.shown) = (all, shown);
        }
        let session = entity.read(cx);
        let selected = (session.selection().selected.iter())
            .filter_map(|&id| session.document().line(id))
            .filter(|line| writes(line))
            .count();
        (self.line_counts.all, selected, self.line_counts.shown)
    }
}
