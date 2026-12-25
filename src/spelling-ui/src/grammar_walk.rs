use std::collections::{BTreeMap, BTreeSet, VecDeque};

use hikari_document::{CommandRefusal, DocumentSession, LineId, Selection};
use hikari_grammar::{
    CheckedText, GrammarFinding, checked_text, context_after, context_before, group_of_rule,
    raw_range, replace_grammar, utf16_to_byte,
};
use hikari_shell::CurrentMisspell;
use hikari_spelling::spells_translation;

use crate::grammar::GRAMMAR_MAX_LINE_UTF16;

const CHECKS_IN_FLIGHT: usize = 4;
const LINES_PER_TURN: usize = 256;
const KEPT_TEXT_BYTES: usize = 1 << 20;
const CONTEXT_UTF16: usize = 40;

struct Check {
    raw: String,
    text: CheckedText,
}

struct Finding {
    line: usize,
    found: GrammarFinding,
    handled: bool,
}

/// What [`GrammarWalk::pump`] wants next: `texts` checked, and another turn when `again` is set.
#[derive(Default)]
pub(crate) struct Turn {
    pub texts: Vec<(usize, String)>,
    pub again: bool,
    pub shown: bool,
}

/// The finding the walk is stopped on, with the text around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarWalkFinding {
    pub index: usize,
    /// 1-based; 0 once the line is gone.
    pub line: usize,
    pub rule: String,
    pub message: String,
    pub before: String,
    pub text: String,
    pub after: String,
    pub suggestions: Vec<String>,
    pub word: bool,
}

/// A grammar check of a whole document from its active line. Answers may come in any order;
/// findings join in line order.
pub(crate) struct GrammarWalk {
    translation: bool,
    lines: Vec<LineId>,
    queue: VecDeque<usize>,
    pending: BTreeSet<usize>,
    arrived: BTreeMap<usize, Vec<GrammarFinding>>,
    checks: BTreeMap<usize, Check>,
    findings: Vec<Finding>,
    current: Option<usize>,
    checked: usize,
    cancelled: bool,
}

impl GrammarWalk {
    pub fn new(session: &DocumentSession) -> Self {
        let document = session.document();
        let mut lines: Vec<LineId> = document.lines().map(|line| line.id).collect();
        let active = session.selection().active;
        let first = lines.iter().position(|&id| Some(id) == active);
        lines.rotate_left(first.unwrap_or(0));
        Self {
            translation: spells_translation(document),
            queue: (0..lines.len()).collect(),
            lines,
            pending: BTreeSet::new(),
            arrived: BTreeMap::new(),
            checks: BTreeMap::new(),
            findings: Vec::new(),
            current: None,
            checked: 0,
            cancelled: false,
        }
    }

    pub fn total(&self) -> usize {
        self.lines.len()
    }

    pub fn checked(&self) -> usize {
        self.checked
    }

    pub fn count(&self) -> usize {
        self.findings.len()
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn walking(&self) -> bool {
        !self.cancelled && self.checked < self.lines.len()
    }

    pub fn waits_for_answers(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn pump(&mut self, session: &DocumentSession) -> Turn {
        let mut turn = Turn::default();
        if self.cancelled {
            return turn;
        }
        let mut kept = self.drop_finished_texts();
        let mut read = 0;
        while self.pending.len() < CHECKS_IN_FLIGHT && kept < KEPT_TEXT_BYTES {
            if read == LINES_PER_TURN {
                turn.again = !self.queue.is_empty();
                break;
            }
            let Some(index) = self.queue.pop_front() else {
                break;
            };
            read += 1;
            let Some(check) = self.read_line(index, session) else {
                self.arrived.insert(index, Vec::new());
                continue;
            };
            kept += check.raw.len();
            turn.texts.push((index, check.text.text.clone()));
            self.checks.insert(index, check);
            self.pending.insert(index);
        }
        let joined = self.join_arrived();
        if kept >= KEPT_TEXT_BYTES && joined && !self.queue.is_empty() {
            turn.again = true;
        }
        if self.current.is_none() {
            self.next_finding();
            turn.shown = self.current.is_some();
        }
        turn
    }

    /// Takes the answer for line `index`; `false` when it was no longer waited for.
    pub fn arrive(&mut self, index: usize, findings: Vec<GrammarFinding>) -> bool {
        let waited = self.pending.remove(&index);
        if waited {
            self.arrived.insert(index, findings);
        }
        waited
    }

    pub fn stop(&mut self) {
        self.pending.clear();
        self.queue.clear();
        self.arrived.clear();
        self.cancelled = self.checked < self.lines.len();
    }

    pub fn forget_finding(&mut self) {
        self.current = None;
    }

    /// Asks again for every line whose answer hasn't joined, because the dictionaries changed.
    pub fn ask_again(&mut self) {
        let mut again = std::mem::take(&mut self.pending);
        again.extend(std::mem::take(&mut self.arrived).into_keys());
        for index in again.into_iter().rev() {
            self.queue.push_front(index);
        }
    }

    pub fn start_over(&mut self) {
        self.pending.clear();
        self.arrived.clear();
        self.checks.clear();
        self.findings.clear();
        self.current = None;
        self.checked = 0;
        self.queue.clear();
        if !self.cancelled {
            self.queue.extend(0..self.lines.len());
        }
    }

    /// Drops the findings of rules that were turned off, and asks again for the lines in flight.
    pub fn keep_rules(&mut self, is_on: impl Fn(&str) -> bool) {
        for finding in &mut self.findings {
            finding.handled |= !is_on(&finding.found.rule);
        }
        for findings in self.arrived.values_mut() {
            findings.retain(|found| is_on(&found.rule));
        }
        for index in std::mem::take(&mut self.pending).into_iter().rev() {
            self.queue.push_front(index);
        }
        if self.current.is_some_and(|at| self.findings[at].handled) {
            self.next_finding();
        }
    }

    pub fn ignore(&mut self) {
        if let Some(at) = self.current {
            self.findings[at].handled = true;
            self.next_finding();
        }
    }

    /// Ignores every finding of the current one's rule group; `None` when the rule has no group.
    pub fn ignore_group(&mut self) -> Option<usize> {
        let at = self.current?;
        let group = group_of_rule(&self.findings[at].found.rule);
        self.findings[at].handled = true;
        if group.is_some() {
            for finding in &mut self.findings {
                finding.handled |= group_of_rule(&finding.found.rule) == group;
            }
        }
        self.next_finding();
        group
    }

    /// The word a dictionary could take: the current finding's text if it is one.
    pub fn current_word(&self) -> Option<String> {
        let finding = &self.findings[self.current?];
        finding.found.word.then(|| self.covered(finding).to_owned())
    }

    pub fn word_added(&mut self, word: &str) {
        for at in 0..self.findings.len() {
            let finding = &self.findings[at];
            if finding.found.word && !finding.handled && self.covered(finding) == word {
                self.findings[at].handled = true;
            }
        }
        self.next_finding();
    }

    /// Replaces the current finding's text and moves on, also when `session` refuses.
    pub fn replace(
        &mut self,
        session: &mut DocumentSession,
        replacement: &str,
    ) -> Result<(), CommandRefusal> {
        let Some(at) = self.current else {
            return Ok(());
        };
        session.commit_draft();
        let line = self.findings[at].line;
        let (start, end) = (self.findings[at].found.start, self.findings[at].found.end);
        self.findings[at].handled = true;
        let replaced = replace_grammar(
            session,
            self.lines[line],
            self.translation,
            &self.checks[&line].raw,
            start,
            end,
            replacement,
        );
        if replaced.is_ok() {
            self.shift_findings(line, start, end, replacement.encode_utf16().count());
            if let Some(check) = self.read_line(line, session) {
                self.checks.insert(line, check);
            }
        }
        self.next_finding();
        replaced.map(|_| ())
    }

    /// Selects the current finding's line, passing over lines that are gone.
    pub fn show_current(&mut self, session: &mut DocumentSession) {
        while let Some(at) = self.current {
            let line = self.findings[at].line;
            let id = self.lines[line];
            if session.document().line(id).is_some() {
                session.commit_draft();
                if session.navigate_to(id) {
                    session.set_selection(Selection::single(id));
                }
                return;
            }
            for finding in &mut self.findings {
                finding.handled |= finding.line == line;
            }
            self.next_finding();
        }
    }

    /// Where the current finding is in its line, if the line still reads as it was checked.
    pub fn current_mark(&self, session: &DocumentSession) -> Option<CurrentMisspell> {
        let finding = &self.findings[self.current?];
        let check = self.checks.get(&finding.line)?;
        let id = self.lines[finding.line];
        if self.line_text(id, session)? != check.raw {
            return None;
        }
        let range = raw_range(&check.text, finding.found.start, finding.found.end)?;
        CurrentMisspell::from_utf8_range(id, &check.raw, range.start, range.end)
    }

    pub fn finding(&self, session: &DocumentSession) -> Option<GrammarWalkFinding> {
        let at = self.current?;
        let finding = &self.findings[at];
        let text = self.checks.get(&finding.line)?.text.text.as_str();
        let (start, end) = byte_range(text, &finding.found)?;
        let row = session.document().row(self.lines[finding.line]);
        Some(GrammarWalkFinding {
            index: at + 1,
            line: row.map_or(0, |row| row + 1),
            rule: finding.found.rule.clone(),
            message: finding.found.message.clone(),
            before: context_before(&text[..start], CONTEXT_UTF16),
            text: text[start..end].to_owned(),
            after: context_after(&text[end..], CONTEXT_UTF16),
            suggestions: finding.found.suggestions.clone(),
            word: finding.found.word,
        })
    }

    fn line_text(&self, id: LineId, session: &DocumentSession) -> Option<String> {
        let line = session.document().line(id)?;
        let raw = if self.translation {
            line.translation()
        } else {
            &line.text
        };
        Some(String::from_utf8_lossy(raw).into_owned())
    }

    fn read_line(&self, index: usize, session: &DocumentSession) -> Option<Check> {
        let id = self.lines[index];
        if session.document().line(id)?.comment {
            return None;
        }
        let raw = self.line_text(id, session)?;
        if raw.encode_utf16().count() > GRAMMAR_MAX_LINE_UTF16 {
            return None;
        }
        let text = checked_text(&raw, session.document().parts().format);
        (!text.text.trim().is_empty()).then_some(Check { raw, text })
    }

    fn covered(&self, finding: &Finding) -> &str {
        self.checks
            .get(&finding.line)
            .and_then(|check| {
                let text = check.text.text.as_str();
                let (start, end) = byte_range(text, &finding.found)?;
                text.get(start..end)
            })
            .unwrap_or_default()
    }

    fn drop_finished_texts(&mut self) -> usize {
        let open: BTreeSet<usize> = self
            .findings
            .iter()
            .filter(|finding| !finding.handled)
            .map(|finding| finding.line)
            .collect();
        let checked = self.checked;
        self.checks
            .retain(|index, _| *index >= checked || open.contains(index));
        self.checks.values().map(|check| check.raw.len()).sum()
    }

    fn join_arrived(&mut self) -> bool {
        let before = self.checked;
        while let Some(mut findings) = self.arrived.remove(&self.checked) {
            findings.sort_by_key(|found| (found.start, found.end));
            let line = self.checked;
            self.findings
                .extend(findings.into_iter().map(|found| Finding {
                    line,
                    found,
                    handled: false,
                }));
            self.checked += 1;
        }
        self.checked > before
    }

    fn next_finding(&mut self) {
        let from = self.current.map_or(0, |at| at + 1);
        let open = |at: &usize| !self.findings[*at].handled;
        self.current = (from..self.findings.len())
            .find(open)
            .or_else(|| (0..from.min(self.findings.len())).find(open));
    }

    fn shift_findings(&mut self, line: usize, start: usize, end: usize, new_len: usize) {
        for finding in &mut self.findings {
            if finding.line != line || finding.handled {
                continue;
            }
            let found = &mut finding.found;
            if found.start >= end {
                found.start = found.start - end + start + new_len;
                found.end = found.end - end + start + new_len;
            } else if found.end > start {
                finding.handled = true;
            }
        }
    }
}

fn byte_range(text: &str, found: &GrammarFinding) -> Option<(usize, usize)> {
    Some((
        utf16_to_byte(text, found.start)?,
        utf16_to_byte(text, found.end)?,
    ))
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;

    use super::*;

    const HEADER: &str = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    fn session(lines: &[&str]) -> DocumentSession {
        let mut text = HEADER.to_owned();
        for line in lines {
            let (kind, line) = line
                .strip_prefix('#')
                .map_or(("Dialogue", *line), |comment| ("Comment", comment));
            text += &format!("{kind}: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{line}\n");
        }
        DocumentSession::from_loaded(load_ass(text.as_bytes()))
    }

    fn found(rule: &str, start: usize, end: usize) -> GrammarFinding {
        GrammarFinding {
            start,
            end,
            rule: rule.to_owned(),
            message: String::new(),
            suggestions: Vec::new(),
            word: rule == "SpellCheck",
        }
    }

    fn shown(walk: &GrammarWalk, session: &DocumentSession) -> Option<(usize, String)> {
        walk.finding(session).map(|found| (found.line, found.text))
    }

    #[test]
    fn findings_come_in_line_order_from_the_active_line_and_survive_edits() {
        let mut session = session(&["first bad", "#comment", "{\\i1}an 𝒜 an cat", "last bad"]);
        let third = session.document().lines().nth(2).unwrap().id;
        session.set_selection(Selection::single(third));
        let mut walk = GrammarWalk::new(&session);

        let texts = walk.pump(&session).texts;
        assert_eq!(
            texts,
            [
                (0, "an 𝒜 an cat".to_owned()),
                (1, "last bad".to_owned()),
                (2, "first bad".to_owned()),
            ]
        );
        assert!(walk.arrive(2, vec![found("SpellCheck", 6, 9)]));
        assert!(walk.arrive(1, vec![found("SpellCheck", 5, 8)]));
        assert!(!walk.pump(&session).shown);
        let answer = vec![found("AnA", 6, 8), found("AnA", 0, 2)];
        assert!(walk.arrive(0, answer));
        assert!(walk.pump(&session).shown);
        assert!(!walk.walking());
        assert_eq!(shown(&walk, &session), Some((3, "an".to_owned())));

        walk.replace(&mut session, "another").unwrap();
        assert_eq!(shown(&walk, &session), Some((3, "an".to_owned())));
        walk.replace(&mut session, "a").unwrap();
        let line = session.document().line(third).unwrap();
        assert_eq!(line.text, "{\\i1}another 𝒜 a cat".as_bytes());
        assert_eq!(shown(&walk, &session), Some((4, "bad".to_owned())));

        assert_eq!(walk.current_word().as_deref(), Some("bad"));
        walk.word_added("bad");
        assert_eq!(shown(&walk, &session), None);
    }

    #[test]
    fn a_line_that_changed_since_it_was_checked_is_not_replaced() {
        let mut session = session(&["an cat"]);
        let id = session.document().lines().next().unwrap().id;
        let mut walk = GrammarWalk::new(&session);
        walk.pump(&session);
        walk.arrive(0, vec![found("AnA", 0, 2)]);
        walk.pump(&session);
        assert!(session.edit_draft_text(id, b"my cat".to_vec()));
        walk.show_current(&mut session);
        assert_eq!(session.document().line(id).unwrap().text, b"my cat");
        assert_eq!(walk.current_mark(&session), None);
        assert!(session.edit_draft_text(id, b"the cat".to_vec()));
        assert_eq!(
            walk.replace(&mut session, "a"),
            Err(CommandRefusal::StaleRevision)
        );
        let line = session.document().line(id).unwrap();
        assert_eq!(line.text, b"the cat");
        assert_eq!(shown(&walk, &session), None);
    }
}
