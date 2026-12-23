use std::collections::HashMap;

use hikari_subtitle::{Line, LineId};

use crate::{Selection, SubtitleDocument};

fn is_same(a: &Line, b: &Line) -> bool {
    a.comment == b.comment
        && a.start == b.start
        && a.end == b.end
        && a.style == b.style
        && a.actor == b.actor
        && a.text == b.text
}

impl Selection {
    /// The selection on the lines that stand in `after` where its lines stood in `before`, counted
    /// from the end when only what comes earlier changed.
    pub fn kept_after_reload(&self, before: &SubtitleDocument, after: &SubtitleDocument) -> Self {
        let old: Vec<&Line> = before.lines().map(|line| &**line).collect();
        let new: Vec<&Line> = after.lines().map(|line| &**line).collect();
        let pairs = || old.iter().rev().zip(new.iter().rev());
        let same_at_end = pairs().take_while(|(a, b)| is_same(a, b)).count();
        let same_at_start = old
            .iter()
            .zip(&new)
            .take_while(|(a, b)| is_same(a, b))
            .count();
        let rows: HashMap<LineId, usize> = old
            .iter()
            .enumerate()
            .map(|(row, it)| (it.id, row))
            .collect();
        let kept = |line: LineId| {
            let row = *rows.get(&line)?;
            let from_end = old.len() - row;
            let row = if row >= same_at_start && from_end <= same_at_end {
                new.len() - from_end
            } else {
                row.min(new.len().checked_sub(1)?)
            };
            Some(new[row].id)
        };
        Self {
            active: self.active.and_then(kept),
            selected: self.selected.iter().copied().filter_map(kept).collect(),
            anchor: self.anchor.and_then(kept),
            extent: self.extent.and_then(kept),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DocumentSession;
    use hikari_ass::load_ass;

    fn document(texts: &[&str]) -> SubtitleDocument {
        let mut ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n".to_owned();
        for text in texts {
            ass += &format!("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n");
        }
        let session = DocumentSession::from_loaded(load_ass(ass.as_bytes()));
        session.document().clone()
    }

    #[test]
    fn a_reload_keeps_the_selected_line_when_lines_come_or_go_around_it() {
        let before = document(&["one", "two", "three"]);
        let two = before.lines().nth(1).unwrap().id;
        for (after, expected) in [
            (&["one", "two", "three", "four"][..], "two"),
            (&["zero", "one", "two", "three"], "two"),
            (&["one", "changed", "three"], "changed"),
            (&["one"], "one"),
        ] {
            let after = document(after);
            let kept = Selection::single(two).kept_after_reload(&before, &after);
            let active = after.line(kept.active.unwrap()).unwrap();
            assert_eq!(String::from_utf8_lossy(&active.text), expected);
            assert_eq!(kept.selected.len(), 1);
        }
        let none = Selection::single(two).kept_after_reload(&before, &document(&[]));
        assert_eq!(none.active, None);
    }
}
