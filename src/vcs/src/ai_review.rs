use std::path::Path;

use serde::Deserialize;

use crate::engine::GitEngine;
use crate::error::VcsFailure;
use crate::file_change::{Compared, FileVersion};
use crate::hosts::discussion::TextLine;
use crate::line_places::LinePlaces;
use crate::pull_request::RequestedChanges;
use crate::summary::{ChangeSummary, SummaryLimits};
use crate::text_diff::{TextHunk, diff_text};

/// A pull request's changes as an AI reads them, and where its comments on them belong.
#[derive(Debug, Clone, Default)]
pub struct ReviewedChanges {
    pub summary: ChangeSummary,
    files: Vec<ReviewedFile>,
}

#[derive(Debug, Clone)]
struct ReviewedFile {
    path: String,
    old_path: Option<String>,
    /// `None` when its comments count text lines.
    places: Option<(LinePlaces, LinePlaces)>,
    hunks: Vec<TextHunk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub path: String,
    pub old_path: Option<String>,
    pub line: TextLine,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrittenReview {
    /// With the comments that fit on no changed Line.
    pub summary: String,
    pub comments: Vec<ReviewComment>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    summary: String,
    comments: Vec<Said>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Said {
    file: String,
    line: Option<u32>,
    old_line: Option<u32>,
    text: String,
}

impl Said {
    fn as_words(&self) -> String {
        let text = self.text.trim();
        match (self.file.as_str(), self.line.or(self.old_line)) {
            ("", _) => text.to_owned(),
            (file, Some(line)) => format!("{file} #{line}: {text}"),
            (file, None) => format!("{file}: {text}"),
        }
    }
}

impl ReviewedFile {
    fn place(&self, said: &Said) -> Option<TextLine> {
        let line_of = |places: &LinePlaces, number: u32| {
            let row = (number as usize).checked_sub(1)?;
            match &self.places {
                Some(_) => places.head(row),
                None => Some(row),
            }
        };
        let none = LinePlaces::default();
        let (old, new) = match &self.places {
            Some((old, new)) => (old, new),
            None => (&none, &none),
        };
        let counted = |line: usize| u32::try_from(line + 1).ok();
        if let Some(number) = said.line {
            let line = line_of(new, number)?;
            let is_changed = self.hunks.iter().any(|hunk| hunk.new.contains(&line));
            return is_changed.then_some(TextLine {
                old: None,
                new: counted(line),
            });
        }
        let line = line_of(old, said.old_line?)?;
        let is_changed = self.hunks.iter().any(|hunk| hunk.old.contains(&line));
        is_changed.then_some(TextLine {
            old: counted(line),
            new: None,
        })
    }
}

impl ReviewedChanges {
    /// Puts each comment of the answer on its text line. `None` when it isn't a review.
    pub fn read_answer(&self, answer: &str) -> Option<WrittenReview> {
        let object = answer.find('{')?..=answer.rfind('}')?;
        let answer: Answer = serde_json::from_str(answer.get(object)?).ok()?;
        let mut review = WrittenReview::default();
        let mut words = vec![answer.summary.trim().to_owned()];
        for said in answer.comments {
            if said.text.trim().is_empty() {
                continue;
            }
            let file = self.files.iter().find(|file| file.path == said.file);
            let placed = file.and_then(|file| Some((file, file.place(&said)?)));
            match placed {
                Some((file, line)) => review.comments.push(ReviewComment {
                    path: file.path.clone(),
                    old_path: file.old_path.clone(),
                    line,
                    text: said.text.trim().to_owned(),
                }),
                None => words.push(said.as_words()),
            }
        }
        words.retain(|word| !word.is_empty());
        review.summary = words.join("\n\n");
        Some(review)
    }
}

impl GitEngine {
    pub fn changes_for_review(
        &self,
        repo: &Path,
        changes: &RequestedChanges,
        head_commit: &str,
        is_kept_back: impl Fn(&str) -> bool,
    ) -> Result<ReviewedChanges, VcsFailure> {
        let mut reviewed = ReviewedChanges::default();
        for file in &changes.files {
            let old_path = file.old_path.as_deref();
            if is_kept_back(&file.path) || old_path.is_some_and(&is_kept_back) {
                reviewed.summary.kept_back.push(file.path.clone());
                continue;
            }
            let compared = Compared::Between {
                base: changes.since.clone(),
                head: head_commit.to_owned(),
            };
            let change = self.file_change(repo, &file.path, old_path, compared)?;
            reviewed.summary.add(&change, SummaryLimits::REVIEW);
            let (old, new) = match (&change.old, &change.new) {
                (FileVersion::Text(old), FileVersion::Text(new)) => (&old[..], &new[..]),
                (FileVersion::Missing, FileVersion::Text(new)) => (&[][..], &new[..]),
                _ => continue,
            };
            let places = LinePlaces::are_in(&file.path).then(|| {
                let read = |text| LinePlaces::read(text, &file.path);
                (read(old), read(new))
            });
            reviewed.files.push(ReviewedFile {
                path: file.path.clone(),
                old_path: file.old_path.clone(),
                places,
                hunks: diff_text(old, new),
            });
        }
        Ok(reviewed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[Script Info]\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    fn file(path: &str, old: &str, new: &str) -> ReviewedFile {
        let read = |text: &str| LinePlaces::read(text.as_bytes(), path);
        ReviewedFile {
            path: path.to_owned(),
            old_path: None,
            places: LinePlaces::are_in(path).then(|| (read(old), read(new))),
            hunks: diff_text(old.as_bytes(), new.as_bytes()),
        }
    }

    #[test]
    fn comments_go_on_changed_text_lines_and_the_others_into_the_summary() {
        let line =
            |text: &str| format!("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n");
        let old = format!("{HEAD}{}{}{}", line("One"), line("Two"), line("Gone"));
        let new = format!("{HEAD}{}{}", line("One"), line("Too"));
        let changes = ReviewedChanges {
            summary: ChangeSummary::default(),
            files: vec![
                file("ep.ass", &old, &new),
                file("a.txt", "x\ny\n", "x\nz\n"),
            ],
        };
        let answer = r#"Here it is:
```json
{"summary": "Good.", "comments": [
  {"file": "ep.ass", "line": 2, "text": "A typo"},
  {"file": "ep.ass", "old_line": 3, "text": "Why?"},
  {"file": "ep.ass", "line": 1, "text": "Unchanged"},
  {"file": "ep.ass", "line": 0, "text": "Nowhere"},
  {"file": "a.txt", "line": 2, "text": "Text"},
  {"file": "b.txt", "text": "Unknown"},
  {"file": "a.txt", "line": 2, "text": " "}
]}
```"#;
        let review = changes.read_answer(answer).unwrap();
        let placed = review.comments.iter().map(|comment| {
            let TextLine { old, new } = comment.line;
            (comment.path.as_str(), old, new, comment.text.as_str())
        });
        assert_eq!(
            placed.collect::<Vec<_>>(),
            [
                ("ep.ass", None, Some(6), "A typo"),
                ("ep.ass", Some(7), None, "Why?"),
                ("a.txt", None, Some(2), "Text"),
            ]
        );
        let summary = "Good.\n\nep.ass #1: Unchanged\n\nep.ass #0: Nowhere\n\nb.txt: Unknown";
        assert_eq!(review.summary, summary);
        assert_eq!(changes.read_answer("I can't do that."), None);
    }
}
