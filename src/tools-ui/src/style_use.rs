use std::collections::HashMap;

use hikari_document::{SharedLine, SubtitleDocument};
use hikari_subtitle::{Record, Sections};

/// How many Lines use each style, kept up from the parts of the file that changed.
#[derive(Default)]
pub(crate) struct StyleUse {
    counted: Option<Sections<SharedLine>>,
    lines: HashMap<Vec<u8>, usize>,
}

type ChangedRecords<'a> = Vec<(&'a [Record<SharedLine>], &'a [Record<SharedLine>])>;

fn changed_records<'a>(
    before: &'a Sections<SharedLine>,
    now: &'a Sections<SharedLine>,
) -> Option<ChangedRecords<'a>> {
    if before.len() != now.len() {
        return None;
    }
    let mut out = Vec::new();
    for (before, now) in before.iter().zip(now.iter()) {
        out.extend(before.records.differing_chunks_pairwise(&now.records)?);
    }
    Some(out)
}

fn styles_of(records: &[Record<SharedLine>]) -> impl Iterator<Item = &[u8]> {
    records.iter().filter_map(|record| match record {
        Record::Line(line) => Some(line.style.as_slice()),
        _ => None,
    })
}

impl StyleUse {
    pub(crate) fn lines(&self, style: &[u8]) -> usize {
        self.lines.get(style).copied().unwrap_or(0)
    }

    /// Returns whether any count changed.
    pub(crate) fn follow(&mut self, document: Option<&SubtitleDocument>) -> bool {
        let before = std::mem::take(&mut self.counted);
        let Some(document) = document else {
            return !std::mem::take(&mut self.lines).is_empty();
        };
        let now = document.parts().sections.clone();
        let changes = before
            .as_ref()
            .and_then(|before| changed_records(before, &now));
        let changed = match changes {
            Some(changes) => self.apply(&changes),
            None => self.count_all(document),
        };
        self.counted = Some(now);
        changed
    }

    fn apply(&mut self, changes: &ChangedRecords<'_>) -> bool {
        let mut differences: HashMap<&[u8], i64> = HashMap::new();
        for (before, now) in changes {
            styles_of(before).for_each(|style| *differences.entry(style).or_default() -= 1);
            styles_of(now).for_each(|style| *differences.entry(style).or_default() += 1);
        }
        differences.retain(|_, difference| *difference != 0);
        for (style, difference) in &differences {
            let lines = self.lines.entry(style.to_vec()).or_default();
            *lines = lines.saturating_add_signed(*difference as isize);
        }
        self.lines.retain(|_, lines| *lines > 0);
        !differences.is_empty()
    }

    fn count_all(&mut self, document: &SubtitleDocument) -> bool {
        let mut counts: HashMap<&[u8], usize> = HashMap::new();
        for line in document.lines() {
            *counts.entry(&line.style).or_default() += 1;
        }
        let lines = (counts.into_iter())
            .map(|(style, lines)| (style.to_vec(), lines))
            .collect();
        let changed = self.lines != lines;
        self.lines = lines;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_document::DocumentSession;

    #[test]
    fn followed_counts_are_the_counted_ones() {
        let mut document = DocumentSession::new_empty_ass().document().clone();
        let first = (**document.lines().next().expect("a line")).clone();
        let mut followed = StyleUse::default();
        let mut follow = |document: &SubtitleDocument| {
            let changed = followed.follow(Some(document));
            let mut counted = StyleUse::default();
            counted.follow(Some(document));
            assert_eq!(followed.lines, counted.lines);
            changed
        };
        assert!(follow(&document));

        let copies = vec![SharedLine::new(first.clone()); 600];
        let ids = document.append_lines(&copies).expect("an events section");
        assert!(follow(&document));

        let mut typed = (**document.line(ids[300]).expect("a copy")).clone();
        typed.text = b"typed".to_vec();
        document.replace_line(SharedLine::new(typed.clone()));
        assert!(!follow(&document), "only a text changed");

        typed.style = b"Sign".as_slice().into();
        document.replace_line(SharedLine::new(typed));
        assert!(follow(&document));
        document.remove_lines_if(|line| line.style == b"Sign");
        assert!(follow(&document));
        assert_eq!(followed.lines(b"Sign"), 0);
        assert_eq!(followed.lines(&first.style), 600);
    }
}
