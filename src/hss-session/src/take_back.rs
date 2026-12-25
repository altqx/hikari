use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_subtitle::{Line, LineId, NativeSource, SharedLine};

/// The Document of an `.ass` right before and right after Convert to .hss put its karaoke, templates and graphs in
/// blocks, for a conversion whose save fails.
pub struct BeforeBlocks {
    before: SubtitleDocument,
    with_blocks: SubtitleDocument,
}

impl BeforeBlocks {
    pub fn new(before: SubtitleDocument, with_blocks: SubtitleDocument) -> Self {
        Self {
            before,
            with_blocks,
        }
    }

    /// The Line to go to for `line`: itself, or the nearest one after it when a block took it, or else before it.
    pub fn line_for(&self, line: LineId) -> Option<LineId> {
        let is_there = |line: &SharedLine| self.with_blocks.line(line.id).is_some();
        let mut before = None;
        let mut is_past = false;
        for other in self.before.lines() {
            is_past |= other.id == line;
            if is_there(other) {
                if is_past {
                    return Some(other.id);
                }
                before = Some(other.id);
            }
        }
        before
    }

    /// Makes `session` an `.ass` again in every undo step. What the blocks took comes back as Lines, and edits made since
    /// then stay.
    pub fn take_back(&self, session: &mut DocumentSession) {
        let converted = self.before.parts().native.as_ref();
        let has_blocks = |now: &NativeSource| converted.is_none_or(|before| !now.is_same(before));
        session.leave_native(|document| {
            if document.parts().native.as_ref().is_some_and(has_blocks) {
                self.put_lines_back(document);
            }
        });
    }

    fn put_lines_back(&self, document: &mut SubtitleDocument) {
        let mut last = None;
        let mut first_ones: Vec<SharedLine> = Vec::new();
        for before in self.before.lines() {
            let Some(shown) = self.with_blocks.line(before.id) else {
                match last {
                    Some(place) => last = document.insert_line_after(place, before).or(last),
                    None => first_ones.push(before.clone()),
                }
                continue;
            };
            let Some(now) = document.line(before.id) else {
                continue;
            };
            last = Some(before.id);
            if shown != before {
                let line = unless_edited(before, shown, now);
                document.restore_line(line);
            }
        }
        let first = document.lines().next().map(|line| line.id);
        match first {
            Some(first) => {
                document.insert_lines_before(first, &first_ones);
            }
            None => {
                document.append_lines(&first_ones);
            }
        }
    }
}

/// `before`, with what `now` has other than `shown`, the Line as its block showed it at first.
fn unless_edited(before: &SharedLine, shown: &Line, now: &Line) -> SharedLine {
    if now == shown {
        return before.clone();
    }
    let mut line = now.clone();
    if now.text == shown.text {
        line.text.clone_from(&before.text);
    }
    if now.comment == shown.comment {
        line.comment = before.comment;
    }
    if now.effect == shown.effect {
        line.effect.clone_from(&before.effect);
    }
    if now.extra() == shown.extra() {
        line.set_extra(before.extra().to_vec());
    }
    SharedLine::new(line)
}
