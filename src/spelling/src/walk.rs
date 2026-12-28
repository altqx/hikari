use crate::checker::{SpellChecker, WordTier};
use crate::scan::{
    Misspell, check_text, find_misspells, is_all_upper_case, line_words, replace_misspell,
    right_case,
};
use crate::scripts::script_of;
use crate::segment::{CaseMapping, SpellingText, is_sea_script};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, DraftChange, InvalidCommitPolicy, Selection,
    SubtitleDocument,
};
use hikari_subtitle::{Line, LineId, SharedLine};
use std::collections::{BTreeSet, HashSet};

/// True when `document` has `TLMode: Yes` in `[Script Info]`.
pub fn spells_translation(document: &SubtitleDocument) -> bool {
    document.script_info(b"TLMode") == Some(b"Yes")
}

/// Replaces `misspell` in the line's draft (or committed text) and commits as one undo step.
/// Returns the caret UTF-8 byte offset after the replacement.
pub fn replace_in_editor(
    session: &mut DocumentSession,
    line: LineId,
    translation: bool,
    misspell: &Misspell,
    replacement: &str,
) -> Result<usize, CommandRefusal> {
    if session.is_read_only() {
        return Err(CommandRefusal::ReadOnly);
    }
    let drafted = session.draft_line() == Some(line);
    if drafted
        && session.draft_problem().is_some()
        && session.invalid_commit_policy() == InvalidCommitPolicy::Block
    {
        return Err(CommandRefusal::InvalidDraft);
    }
    let record: Line = if drafted {
        session.draft_record().ok_or(CommandRefusal::UnknownLine)?
    } else {
        session
            .document()
            .line(line)
            .map(|l| (**l).clone())
            .ok_or(CommandRefusal::UnknownLine)?
    };
    let raw_bytes = if translation {
        record.translation()
    } else {
        &record.text
    };
    let mut text = String::from_utf8_lossy(raw_bytes).into_owned();
    let caret = replace_misspell(
        &misspell.word,
        replacement,
        misspell.range.clone(),
        &mut text,
    );
    let mut change = DraftChange::default();
    if translation {
        change.translation = Some(text.into_bytes());
    } else {
        change.text = Some(text.into_bytes());
    }
    if !session.edit_draft(line, &change) {
        return Err(CommandRefusal::Protected);
    }
    if !session.commit_draft_as(b"Correcting spelling errors in the text field")
        && session.draft_line().is_some()
    {
        return Err(CommandRefusal::InvalidDraft);
    }
    Ok(caret)
}

/// Filtering options for [`SpellCheckWalk`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WalkOptions {
    pub ignore_comments: bool,
    pub ignore_upper_case: bool,
}

/// Outcome of a walk replacement action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkResult {
    Unchanged,
    Replaced,
    NothingReplaced,
}

/// Active misspelled word located by [`SpellCheckWalk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMisspell {
    pub line: LineId,
    pub word: String,
    pub start: usize,
    pub end: usize,
    pub suggestions: Vec<String>,
}

/// Cumulative counts reported by a [`SpellCheckWalk`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WalkTally {
    pub found: usize,
    pub replaced: usize,
    pub ignored: usize,
    pub added: usize,
}

fn active_row(session: &DocumentSession) -> usize {
    let Some(active) = session.selection().active else {
        return 0;
    };
    session.document().row(active).unwrap_or(0)
}

fn line_text(document: &SubtitleDocument, row: usize) -> String {
    let Some(line) = document.lines().nth(row) else {
        return String::new();
    };
    let bytes = if spells_translation(document) {
        line.translation()
    } else {
        &line.text
    };
    String::from_utf8_lossy(bytes).into_owned()
}

fn same_no_case(a: &str, b: &str, cases: CaseMapping) -> bool {
    let mut ia = a.chars();
    let mut ib = b.chars();
    loop {
        match (ia.next(), ib.next()) {
            (Some(ca), Some(cb)) => {
                if cases.to_lower(ca) != cases.to_lower(cb) {
                    return false;
                }
            }
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn contains_sea_script(text: &str) -> bool {
    text.chars().filter_map(script_of).any(is_sea_script)
}

/// Walks every line from the active one for the next unignored misspelling; each correction is one undo step.
pub struct SpellCheckWalk {
    spelling: SpellingText,
    last_line: usize,
    last_misspell: usize,
    last_active_line: Option<usize>,
    block_on_active: bool,
    refused: bool,
    ignored: Vec<String>,
    errors: Vec<Misspell>,
    last_text: String,
    current: Option<FoundMisspell>,
    first_line: Option<usize>,
    seen: HashSet<(u64, usize, String)>,
    tally: WalkTally,
}

impl SpellCheckWalk {
    pub fn new(spelling: SpellingText) -> Self {
        Self {
            spelling,
            last_line: 0,
            last_misspell: 0,
            last_active_line: None,
            block_on_active: false,
            refused: false,
            ignored: Vec::new(),
            errors: Vec::new(),
            last_text: String::new(),
            current: None,
            first_line: None,
            seen: HashSet::new(),
            tally: WalkTally::default(),
        }
    }

    pub fn current(&self) -> Option<&FoundMisspell> {
        self.current.as_ref()
    }

    pub fn refused(&self) -> bool {
        self.refused
    }

    pub fn tally(&self) -> WalkTally {
        self.tally
    }

    /// Number of lines from the first walked line to the end of `document`.
    pub fn lines_checked(&self, document: &SubtitleDocument) -> usize {
        let count = document.lines().count();
        match self.first_line {
            Some(first) if first < count => count - first,
            _ => 0,
        }
    }

    /// Whether the active line or its text changed since the current misspelling was found.
    pub fn stale(&self, session: &DocumentSession, other_document: bool) -> bool {
        let current = active_row(session);
        other_document
            || self.last_active_line != Some(current)
            || self.last_text != line_text(session.document(), current)
    }

    /// Restarts checking from the active line.
    pub fn restart(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        options: WalkOptions,
    ) {
        self.last_misspell = 0;
        self.next(checker, session, options);
    }

    /// Restarts when the active line or its text changed; ignores the first activation after finishing.
    pub fn activated(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        options: WalkOptions,
        other_document: bool,
    ) -> bool {
        if self.block_on_active {
            self.block_on_active = false;
            return false;
        }
        if !self.stale(session, other_document) {
            return false;
        }
        self.restart(checker, session, options);
        true
    }

    /// Advances to the next unignored misspelling, navigating the session (including hidden lines).
    pub fn next(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        options: WalkOptions,
    ) -> bool {
        self.refused = false;
        let word = self.find_next_misspell(checker, session, options);
        if word.is_empty() {
            self.current = None;
            self.block_on_active = true;
            return false;
        }
        let text = line_text(session.document(), self.last_line);
        let format = session.document().parts().format;
        let neighbours = line_words(&text, format, &self.spelling);
        let suggestions = checker.suggestions(&word, &neighbours);
        let line_id = session.document().lines().nth(self.last_line).unwrap().id;
        let misspell = &self.errors[self.last_misspell];
        let start = misspell.range.start;
        let end = misspell.range.end;

        if self.last_active_line != Some(self.last_line) {
            if !session.navigate_to(line_id) {
                self.current = None;
                self.refused = true;
                self.block_on_active = true;
                self.last_active_line = None;
                return false;
            }
            session.set_selection(Selection::single(line_id));
            self.last_active_line = Some(self.last_line);
        }
        self.last_text = line_text(session.document(), self.last_line);
        if self.seen.insert((line_id.0, start, word.clone())) {
            self.tally.found += 1;
        }
        self.current = Some(FoundMisspell {
            line: line_id,
            word,
            start,
            end,
            suggestions,
        });
        true
    }

    /// Replaces the current misspelling as one undo step and advances.
    pub fn replace(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        replacement: &str,
        options: WalkOptions,
    ) -> Result<WalkResult, CommandRefusal> {
        if replacement.is_empty()
            || self.errors.is_empty()
            || self.last_misspell >= self.errors.len()
            || self.current.is_none()
        {
            return Ok(WalkResult::Unchanged);
        }
        let Some(line) = session.document().lines().nth(self.last_line) else {
            return Ok(WalkResult::Unchanged);
        };
        let id = line.id;
        let translation = spells_translation(session.document());
        let mut text = line_text(session.document(), self.last_line);
        let misspell = self.errors[self.last_misspell].clone();
        replace_misspell(
            &misspell.word,
            replacement,
            misspell.range.clone(),
            &mut text,
        );
        let value = text.into_bytes();
        let mut touches = BTreeSet::new();
        touches.insert(id);
        let command = Command::new(
            b"Correcting spelling errors".to_vec(),
            session.revision(),
            touches,
            false,
            move |doc: &mut SubtitleDocument| {
                let Some(existing) = doc.line(id) else {
                    return false;
                };
                let mut updated = (**existing).clone();
                if translation {
                    updated.set_translation(value);
                } else {
                    updated.text = value;
                }
                doc.replace_line(SharedLine::new(updated))
            },
        );
        session.run(command)?;
        self.tally.replaced += 1;
        let old_pos = misspell.range.start;
        self.next(checker, session, options);
        // MUST KILL: skips by offset only, so the next line's word at the same offset is skipped too
        if self.current.is_some()
            && self.last_misspell < self.errors.len()
            && self.errors[self.last_misspell].range.start == old_pos
        {
            self.last_misspell += 1;
            self.next(checker, session, options);
        }
        Ok(WalkResult::Replaced)
    }

    /// Replaces every case-insensitive match of `misspell` across the document in one undo step.
    pub fn replace_all(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        misspell: &str,
        replacement: &str,
        options: WalkOptions,
    ) -> Result<WalkResult, CommandRefusal> {
        if replacement.is_empty() || misspell.is_empty() {
            return Ok(WalkResult::Unchanged);
        }
        let cases = self.spelling.cases;
        let lower = |s: &str| -> String { s.chars().map(|c| cases.to_lower(c)).collect() };
        let find = lower(misspell);
        let document = session.document();
        let format = document.parts().format;
        let translation_mode = spells_translation(document);
        let use_reconciled_sea = checker.is_active() && contains_sea_script(&find);

        let mut changes: Vec<(LineId, Vec<u8>)> = Vec::new();
        let mut replaced_count = 0usize;
        for line in document.lines() {
            if line.comment && options.ignore_comments {
                continue;
            }
            let raw = if translation_mode && !line.translation().is_empty() {
                line.translation()
            } else {
                &line.text
            };
            let mut text = String::from_utf8_lossy(raw).into_owned();
            if use_reconciled_sea {
                if !contains_sea_script(&text) {
                    continue;
                }
            } else if !lower(&text).contains(&find) {
                continue;
            }
            let found = if use_reconciled_sea {
                check_text(
                    &text,
                    format,
                    &self.spelling.segment,
                    Some(|w: &str| checker.check_word(w, true)),
                )
                .into_iter()
                .filter(|item| same_no_case(&item.word, &find, cases))
                .collect()
            } else {
                find_misspells(&text, &find, format, &self.spelling.segment, cases)
            };
            if found.is_empty() {
                continue;
            }
            for item in found.iter().rev() {
                let cased = right_case(replacement, &item.word, cases);
                replace_misspell(&item.word, &cased, item.range.clone(), &mut text);
            }
            replaced_count += found.len();
            changes.push((line.id, text.into_bytes()));
        }

        let had_changes = !changes.is_empty();
        if had_changes {
            let touches: BTreeSet<LineId> = changes.iter().map(|(id, _)| *id).collect();
            // MUST KILL: in translation mode an untranslated line's corrected text goes into its translation
            let command = Command::new(
                b"Correcting spelling errors".to_vec(),
                session.revision(),
                touches,
                false,
                move |doc: &mut SubtitleDocument| {
                    for (id, value) in changes {
                        let Some(existing) = doc.line(id) else {
                            return false;
                        };
                        let mut updated = (**existing).clone();
                        if translation_mode {
                            updated.set_translation(value);
                        } else {
                            updated.text = value;
                        }
                        if !doc.replace_line(SharedLine::new(updated)) {
                            return false;
                        }
                    }
                    true
                },
            );
            session.run_on_unlocked(command)?;
            self.tally.replaced += replaced_count;
        }
        self.next(checker, session, options);
        Ok(if had_changes {
            WalkResult::Replaced
        } else {
            WalkResult::NothingReplaced
        })
    }

    pub fn ignore(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        options: WalkOptions,
    ) {
        self.last_misspell += 1;
        self.tally.ignored += 1;
        self.next(checker, session, options);
    }

    pub fn ignore_all(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        word: &str,
        options: WalkOptions,
    ) {
        self.ignored.push(word.to_owned());
        self.tally.ignored += 1;
        self.next(checker, session, options);
    }

    pub fn add_word(
        &mut self,
        checker: &mut SpellChecker,
        session: &mut DocumentSession,
        word: &str,
        options: WalkOptions,
        tier: WordTier,
    ) -> bool {
        let added = checker.add_word(word, tier);
        if added {
            self.tally.added += 1;
        }
        self.next(checker, session, options);
        added
    }

    fn is_ignored(&self, word: &str) -> bool {
        let cases = self.spelling.cases;
        self.ignored
            .iter()
            .any(|item| same_no_case(item, word, cases))
    }

    fn find_next_misspell(
        &mut self,
        checker: &mut SpellChecker,
        session: &DocumentSession,
        options: WalkOptions,
    ) -> String {
        let current = active_row(session);
        if self.last_active_line != Some(current) {
            self.last_line = current;
            self.last_active_line = Some(current);
            self.last_misspell = 0;
        }
        self.first_line = Some(
            self.first_line
                .map_or(self.last_line, |f| f.min(self.last_line)),
        );

        let document = session.document();
        let format = document.parts().format;
        let translation = spells_translation(document);
        let active = checker.is_active();

        for (i, line) in document.lines().enumerate().skip(self.last_line) {
            self.errors.clear();
            if line.comment && options.ignore_comments {
                continue;
            }
            let bytes = if translation {
                line.translation()
            } else {
                &line.text
            };
            let text = String::from_utf8_lossy(bytes);
            self.errors = if active {
                check_text(
                    &text,
                    format,
                    &self.spelling.segment,
                    Some(|w: &str| checker.check_word(w, true)),
                )
            } else {
                Vec::new()
            };
            if i != self.last_line {
                self.last_misspell = 0;
            }
            while self.last_misspell < self.errors.len() {
                let word = &self.errors[self.last_misspell].word;
                if options.ignore_upper_case && is_all_upper_case(word, self.spelling.cases) {
                    self.last_misspell += 1;
                    continue;
                }
                if !self.is_ignored(word) {
                    self.last_line = i;
                    return word.clone();
                }
                self.last_misspell += 1;
            }
            self.last_line = i;
        }
        String::new()
    }
}
