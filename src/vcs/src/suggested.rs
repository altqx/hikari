use std::collections::HashMap;
use std::path::Path;

use hikari_subtitle::{Document, Line, LineId, SharedLine};

use crate::ass_diff::{LineDiffKind, diff_lines_q875};
use crate::engine::GitEngine;
use crate::file_change::FileVersion;
use crate::history::lines_of;
use crate::line_places::LinePlaces;
use crate::row_marks::snapshots;

/// The Lines of the open document `now` as a suggestion wants them. `before` and `after` are the
/// file it was made for, without and with it. `None` when it adds or removes Lines, changes
/// nothing in one, or a Line isn't in `now` as it was. `in_hundredths` as in
/// [`crate::rows_since`].
pub fn suggested_lines(
    before: &Document<SharedLine>,
    after: &Document<SharedLine>,
    now: &Document<SharedLine>,
    in_hundredths: bool,
) -> Option<Vec<(LineId, Line)>> {
    let (old, new) = (
        snapshots(before, in_hundredths),
        snapshots(after, in_hundredths),
    );
    if old.len() != new.len() {
        return None;
    }
    let unchanged = diff_lines_q875(&old, &snapshots(now, in_hundredths));
    let unchanged = unchanged
        .iter()
        .filter(|row| row.kind == LineDiffKind::Unchanged);
    let places: HashMap<usize, usize> = unchanged
        .filter_map(|row| row.old_index.zip(row.new_index))
        .collect();
    let now: Vec<&SharedLine> = now.lines().collect();
    let sides = before.lines().zip(after.lines()).enumerate();
    let mut suggested = Vec::new();
    for (row, (was, wanted)) in sides {
        if old[row].semantic_eq(&new[row]) && was.translation() == wanted.translation() {
            continue;
        }
        let shown = now[*places.get(&row)?];
        let mut line = Line {
            comment: wanted.comment,
            layer: wanted.layer.clone(),
            start: wanted.start.clone(),
            end: wanted.end.clone(),
            style: wanted.style.clone(),
            actor: wanted.actor.clone(),
            margin_left: wanted.margin_left.clone(),
            margin_right: wanted.margin_right.clone(),
            margin_vertical: wanted.margin_vertical.clone(),
            effect: wanted.effect.clone(),
            text: wanted.text.clone(),
            ..Line::clone(shown)
        };
        line.set_translation(wanted.translation().to_vec());
        suggested.push((shown.id, line));
    }
    (!suggested.is_empty()).then_some(suggested)
}

/// An earlier version of a document.
struct Version {
    places: LinePlaces,
    /// The rows that its rows are now.
    now: HashMap<usize, usize>,
}

impl GitEngine {
    /// Which Lines of the open `document` stand where text lines of `path` stood in a commit:
    /// `asked` has commits and text lines, counted from 0.
    pub fn lines_now(
        &self,
        repo: &Path,
        path: &str,
        document: &Document<SharedLine>,
        asked: &[(String, usize)],
    ) -> Vec<Option<LineId>> {
        let ids: Vec<LineId> = document.lines().map(|line| line.id).collect();
        let shown = snapshots(document, !path.to_lowercase().ends_with(".hss"));
        let mut versions: HashMap<&str, Option<Version>> = HashMap::new();
        for (commit, _) in asked {
            versions.entry(commit).or_insert_with(|| {
                let FileVersion::Text(file) = self.file_at(repo, commit, path).ok()? else {
                    return None;
                };
                let rows = diff_lines_q875(&lines_of(path, &file), &shown);
                Some(Version {
                    places: LinePlaces::read(&file, path),
                    now: rows
                        .iter()
                        .filter_map(|row| row.old_index.zip(row.new_index))
                        .collect(),
                })
            });
        }
        let find = |(commit, text_line): &(String, usize)| {
            let version = versions.get(commit.as_str())?.as_ref()?;
            let row = version.places.row_at(*text_line)?;
            ids.get(*version.now.get(&row)?).copied()
        };
        asked.iter().map(find).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(lines: &[&str]) -> Document<SharedLine> {
        let mut text = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, \
                        End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
            .to_owned();
        for (second, line) in lines.iter().enumerate() {
            text += &format!(
                "Dialogue: 0,0:00:{second:02}.00,0:00:{second:02}.50,Default,,0,0,0,,{line}\n"
            );
        }
        Document::new(hikari_ass::load_ass(text.as_bytes()).document)
    }

    #[test]
    fn a_suggestion_changes_its_line_in_the_document_unless_that_is_different_now() {
        let before = document(&["one", "two", "three"]);
        let after = document(&["one", "two!", "three"]);
        let now = document(&["one", "two", "three", "new"]);
        let two = now.lines().nth(1).unwrap().id;
        let suggested = suggested_lines(&before, &after, &now, true).unwrap();
        let texts: Vec<_> = suggested.iter().map(|(id, it)| (*id, &*it.text)).collect();
        assert_eq!(texts, [(two, b"two!".as_slice())]);

        let edited = document(&["one", "2", "three"]);
        assert_eq!(suggested_lines(&before, &after, &edited, true), None);
        let shorter = document(&["one", "three"]);
        assert_eq!(suggested_lines(&before, &shorter, &now, true), None);
        assert_eq!(suggested_lines(&before, &before, &now, true), None);
    }
}
