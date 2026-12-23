use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{AnyElement, App, SharedString, Window};
use hikari_vcs::hosts::discussion::TextLine;
use hikari_vcs::{distance_to_change, text_line_after};

use super::load::Loaded;
use super::rows::Row;

/// A thread or a new comment, and the text line it is about: `None` for the whole file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Remark {
    pub id: SharedString,
    pub line: Option<TextLine>,
}

type Draw = Rc<dyn Fn(&SharedString, &mut Window, &mut App) -> AnyElement>;
type Start = Rc<dyn Fn(TextLine, &mut Window, &mut App)>;

/// What a pull request says about the shown file.
#[derive(Clone)]
pub(crate) struct Remarks {
    pub all: Vec<Remark>,
    /// How many text lines away from a change a new comment can be.
    pub reach: usize,
    pub draw: Draw,
    /// Starts a new comment.
    pub start: Start,
}

/// The text line that a comment on `row` goes to.
pub(super) fn line_of(row: &Row, shown: &Loaded) -> Option<TextLine> {
    let on_new = |new: usize| text_line_after(&shown.hunks, new);
    let on_old = |old: usize| TextLine {
        old: u32::try_from(old + 1).ok(),
        new: None,
    };
    match row {
        Row::Text(row) => row.new.map(on_new).or(row.old.map(on_old)),
        Row::Line(index) => {
            let line = shown.lines.as_ref()?.shown().lines.get(*index)?;
            let [old, new] = shown.places.as_ref()?;
            match line.new_index {
                Some(row) => new.head(row).map(on_new),
                None => old.head(line.old_index?).map(on_old),
            }
        }
        _ => None,
    }
}

/// Whether a remark on `line` goes under `row`.
pub(super) fn is_about(line: TextLine, row: &Row, shown: &Loaded) -> bool {
    let place = |number: Option<u32>| number.map(|number| number as usize - 1);
    let (old, new) = (place(line.old), place(line.new));
    match row {
        Row::Text(row) if new.is_some() => row.new == new,
        Row::Text(row) => row.old == old,
        Row::Line(index) => {
            let Some(diff) = &shown.lines else {
                return false;
            };
            let Some([old_places, new_places]) = &shown.places else {
                return false;
            };
            let row = &diff.shown().lines[*index];
            match (new, old) {
                (Some(new), _) => {
                    let found = new_places.row_at(new);
                    found.is_some() && found == row.new_index
                }
                (None, Some(old)) => {
                    let found = old_places.row_at(old);
                    found.is_some() && found == row.old_index
                }
                (None, None) => false,
            }
        }
        _ => false,
    }
}

impl Remarks {
    pub(super) fn is_on(&self, row: &Row, shown: &Loaded) -> bool {
        let mut lines = self.all.iter().filter_map(|remark| remark.line);
        lines.any(|line| is_about(line, row, shown))
    }

    pub(super) fn can_start(&self, line: TextLine, shown: &Loaded) -> bool {
        distance_to_change(&shown.hunks, line) <= self.reach
    }

    /// Puts the remarks under their rows, and those without a row on top.
    pub(super) fn among(&self, rows: Vec<Row>, shown: &Loaded) -> Vec<Row> {
        let mut under: BTreeMap<Option<usize>, Vec<Row>> = BTreeMap::new();
        for (index, remark) in self.all.iter().enumerate() {
            let row = remark
                .line
                .and_then(|line| rows.iter().position(|row| is_about(line, row, shown)));
            under.entry(row).or_default().push(Row::Remark(index));
        }
        let mut all = under.remove(&None).unwrap_or_default();
        for (index, row) in rows.into_iter().enumerate() {
            all.push(row);
            all.extend(under.remove(&Some(index)).unwrap_or_default());
        }
        all
    }
}
