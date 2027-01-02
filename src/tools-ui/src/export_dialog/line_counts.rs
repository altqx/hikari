use gpui::{Context, Subscription};
use hikari_document::{SessionSerial, SharedLine};
use hikari_export::ExportFormat;
use hikari_hss_session::compiled_line_counts;
use hikari_shell::{GeneratedLinesChanged, GeneratedLinesStore, ShownLines, generated_lines};
use hikari_subtitle::LineId;
use std::collections::HashMap;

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
    /// How many each Line writes, when that isn't one.
    compiled: Option<HashMap<LineId, usize>>,
    _subscriptions: [Subscription; 2],
}

impl LineCounts {
    pub(super) fn new(cx: &mut Context<ExportDialogView>) -> Self {
        let shown = cx.observe_global::<ShownLines>(|this, cx| {
            this.line_counts.counted = None;
            this.styles_changed = true;
            cx.notify();
        });
        let generated = GeneratedLinesStore::global(cx);
        let generated = cx.subscribe(&generated, |this, _, event: &GeneratedLinesChanged, cx| {
            if this.document_id == Some(event.document) {
                this.line_counts.counted = None;
                cx.notify();
            }
        });
        Self {
            counted: None,
            all: 0,
            shown: 0,
            marked: MarkedLines::default(),
            compiled: None,
            _subscriptions: [shown, generated],
        }
    }

    /// How many a Line writes that the format takes.
    pub(super) fn written_by(&self, line: LineId) -> usize {
        let compiled = self.compiled.as_ref();
        compiled.map_or(1, |counts| counts.get(&line).copied().unwrap_or(0))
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
            let view = self.document_id.and_then(|id| generated_lines(id, cx));
            let document = entity.read(cx).document();
            self.line_counts.compiled =
                view.map(|view| compiled_line_counts(document, &view, comments));
            let (mut all, mut shown) = (0, 0);
            for line in entity
                .read(cx)
                .document()
                .lines()
                .filter(|line| writes(line))
            {
                let written = self.line_counts.written_by(line.id);
                all += written;
                if (self.shown_lines.as_ref()).is_none_or(|lines| lines.contains(&line.id)) {
                    shown += written;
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
            .map(|line| self.line_counts.written_by(line.id))
            .sum();
        (self.line_counts.all, selected, self.line_counts.shown)
    }
}
