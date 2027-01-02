use std::collections::BTreeSet;

use hikari_ass::clipboard_rows::{clipboard_rows, raw_time_text};
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection};
use hikari_seams::RegexEngine;
use hikari_subtitle::{DocumentTime, Line, LineId, SharedLine, SubtitleFormat, TimeField};

use crate::wx_regex::compile_wx_regex;

const K_CONTAINS: i32 = 1;
const K_NOT_CONTAINS: i32 = 2;
const K_MATCH_CASE: i32 = 1 << 2;
const K_REGULAR_EXPRESSIONS: i32 = 1 << 3;
const K_FIELD_TEXT: i32 = 1 << 4;
const K_FIELD_STYLE: i32 = 1 << 5;
const K_FIELD_ACTOR: i32 = 1 << 6;
const K_FIELD_EFFECT: i32 = 1 << 7;
const K_FIELD_START_TIME: i32 = 1 << 8;
const K_FIELD_END_TIME: i32 = 1 << 9;
const K_DIALOGUES: i32 = 1 << 10;
const K_COMMENTS: i32 = 1 << 11;
const K_SELECT: i32 = 1 << 12;
const K_ADD_TO_SELECTION: i32 = 1 << 13;
const K_DESELECT: i32 = 1 << 14;
const K_DO_NOTHING: i32 = 1 << 15;
const K_DO_COPY: i32 = 1 << 16;
const K_DO_CUT: i32 = 1 << 17;
const K_DO_MOVE_ON_START: i32 = 1 << 18;
const K_DO_MOVE_ON_END: i32 = 1 << 19;
const K_DO_SET_ASS_COMMENT: i32 = 1 << 20;
const K_DO_DELETE: i32 = 1 << 21;
const K_FIELD_OVERLAPS: i32 = 1 << 22;
const K_EXACT_MATCH: i32 = 1 << 23;
const K_INTERSECT: i32 = 1 << 24;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SelectField {
    #[default]
    Text,
    Style,
    Actor,
    Effect,
    Start,
    End,
    Overlaps,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SelectMatch {
    #[default]
    Contains,
    Exact,
    Regex,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SelectMode {
    #[default]
    Select,
    AddToSelection,
    Deselect,
    Intersect,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SelectAction {
    #[default]
    None,
    Copy,
    Cut,
    MoveToBeginning,
    MoveToEnd,
    SetAsComment,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectLinesSettings {
    pub find: Vec<u8>,
    pub with: bool,
    pub match_case: bool,
    pub match_kind: SelectMatch,
    pub field: SelectField,
    pub dialogues: bool,
    pub comments: bool,
    pub mode: SelectMode,
    pub action: SelectAction,
}

impl Default for SelectLinesSettings {
    fn default() -> Self {
        Self {
            find: Vec::new(),
            with: true,
            match_case: false,
            match_kind: SelectMatch::Contains,
            field: SelectField::Text,
            dialogues: true,
            comments: false,
            mode: SelectMode::Select,
            action: SelectAction::None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectLinesResult {
    /// The Lines the search found, whatever becomes of the selection.
    pub found: usize,
    /// The Lines that join or leave the selection.
    pub count: usize,
    /// The Lines the action takes, or those left selected without one.
    pub acted: usize,
    pub clipboard: Option<Vec<u8>>,
    pub invalid_expression: Option<(String, String)>,
    pub match_errors: Vec<String>,
}

/// Decodes legacy Select Lines option bits plus Exact (`1 << 23`) and Intersect (`1 << 24`).
pub fn select_lines_from_options(options: i32) -> SelectLinesSettings {
    let field = if options & K_FIELD_TEXT != 0 {
        SelectField::Text
    } else if options & K_FIELD_STYLE != 0 {
        SelectField::Style
    } else if options & K_FIELD_ACTOR != 0 {
        SelectField::Actor
    } else if options & K_FIELD_EFFECT != 0 {
        SelectField::Effect
    } else if options & K_FIELD_START_TIME != 0 {
        SelectField::Start
    } else if options & K_FIELD_END_TIME != 0 {
        SelectField::End
    } else if options & K_FIELD_OVERLAPS != 0 {
        SelectField::Overlaps
    } else {
        SelectField::Text
    };
    let match_kind = if options & K_REGULAR_EXPRESSIONS != 0 {
        SelectMatch::Regex
    } else if options & K_EXACT_MATCH != 0 {
        SelectMatch::Exact
    } else {
        SelectMatch::Contains
    };
    let mode = if options & K_ADD_TO_SELECTION != 0 {
        SelectMode::AddToSelection
    } else if options & K_DESELECT != 0 {
        SelectMode::Deselect
    } else if options & K_INTERSECT != 0 {
        SelectMode::Intersect
    } else {
        SelectMode::Select
    };
    let action = if options & K_DO_COPY != 0 {
        SelectAction::Copy
    } else if options & K_DO_CUT != 0 {
        SelectAction::Cut
    } else if options & K_DO_MOVE_ON_START != 0 {
        SelectAction::MoveToBeginning
    } else if options & K_DO_MOVE_ON_END != 0 {
        SelectAction::MoveToEnd
    } else if options & K_DO_SET_ASS_COMMENT != 0 {
        SelectAction::SetAsComment
    } else if options & K_DO_DELETE != 0 {
        SelectAction::Delete
    } else {
        SelectAction::None
    };
    SelectLinesSettings {
        find: Vec::new(),
        with: options & K_NOT_CONTAINS == 0,
        match_case: options & K_MATCH_CASE != 0,
        match_kind,
        field,
        dialogues: (options & K_DIALOGUES != 0) || (options & K_COMMENTS == 0),
        comments: options & K_COMMENTS != 0,
        mode,
        action,
    }
}

impl SelectAction {
    pub const fn removes_lines(self) -> bool {
        matches!(self, Self::Cut | Self::Delete)
    }

    pub const fn changes_document(self) -> bool {
        !matches!(self, Self::None | Self::Copy)
    }
}

pub fn select_lines_options(s: &SelectLinesSettings) -> i32 {
    let mut options = if s.with { K_CONTAINS } else { K_NOT_CONTAINS };
    if s.match_case {
        options |= K_MATCH_CASE;
    }
    match s.match_kind {
        SelectMatch::Regex => options |= K_REGULAR_EXPRESSIONS,
        SelectMatch::Exact => options |= K_EXACT_MATCH,
        SelectMatch::Contains => {}
    }
    options |= match s.field {
        SelectField::Text => K_FIELD_TEXT,
        SelectField::Style => K_FIELD_STYLE,
        SelectField::Actor => K_FIELD_ACTOR,
        SelectField::Effect => K_FIELD_EFFECT,
        SelectField::Start => K_FIELD_START_TIME,
        SelectField::End => K_FIELD_END_TIME,
        SelectField::Overlaps => K_FIELD_OVERLAPS,
    };
    if s.dialogues {
        options |= K_DIALOGUES;
    }
    if s.comments {
        options |= K_COMMENTS;
    }
    options |= match s.mode {
        SelectMode::Intersect => K_INTERSECT,
        SelectMode::Select => K_SELECT,
        SelectMode::AddToSelection => K_ADD_TO_SELECTION,
        SelectMode::Deselect => K_DESELECT,
    };
    options |= K_DO_NOTHING << (s.action as i32);
    options
}

// MUST KILL: cut to 20 only when it already had more, and erases without stepping back
pub fn add_recent_selection(mut recent: Vec<Vec<u8>>, text: &[u8]) -> Vec<Vec<u8>> {
    let mut i = 0;
    while i < recent.len() {
        if recent[i].as_slice() == text {
            recent.remove(i);
        }
        i += 1;
    }
    let before = recent.len();
    recent.insert(0, text.to_vec());
    if before > 20 {
        recent.truncate(20);
    }
    recent
}

/// A regular expression that matches only the whole given style names.
pub fn styles_pattern(styles: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"^(?:".to_vec();
    for (i, style) in styles.iter().enumerate() {
        if i > 0 {
            out.push(b'|');
        }
        for &b in style {
            if br"\|[](){}*+.?^$".contains(&b) {
                out.push(b'\\');
            }
            out.push(b);
        }
    }
    out.extend_from_slice(b")$");
    out
}

fn translation_mode(session: &DocumentSession) -> bool {
    session.document().script_info(b"TLMode") == Some(b"Yes")
}

fn raw_time_field(time: &TimeField, frame: Option<i64>, format: SubtitleFormat) -> Vec<u8> {
    raw_time_text(time.value.microseconds() / 1000, frame, format)
}

fn field_text(line: &Line, field: SelectField, format: SubtitleFormat, tl_mode: bool) -> Vec<u8> {
    match field {
        SelectField::Style => line.style.to_vec(),
        SelectField::Actor => line.actor.clone(),
        SelectField::Effect => line.effect.clone(),
        SelectField::Start => raw_time_field(&line.start, line.start_frame(), format),
        SelectField::End => raw_time_field(&line.end, line.end_frame(), format),
        SelectField::Text | SelectField::Overlaps => {
            if tl_mode && !line.translation().is_empty() {
                line.translation().to_vec()
            } else {
                line.text.clone()
            }
        }
    }
}

fn overlapping_lines(
    lines: &[&SharedLine],
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> BTreeSet<LineId> {
    let mut dialogue: Vec<&SharedLine> = lines
        .iter()
        .copied()
        .filter(|l| !l.comment && visible.is_none_or(|f| f(l.id)))
        .collect();
    dialogue.sort_by_key(|l| l.start.value.microseconds());
    let mut out = BTreeSet::new();
    let mut end = 0_i64;
    for l in dialogue {
        if l.start.value.microseconds() >= end {
            end = l.end.value.microseconds();
        } else {
            out.insert(l.id);
        }
    }
    out
}

struct Found {
    lines: Vec<SharedLine>,
    selection: Selection,
    acted: Vec<LineId>,
    result: SelectLinesResult,
}

fn find_lines(
    session: &DocumentSession,
    settings: &SelectLinesSettings,
    regex_engine: &dyn RegexEngine,
    visible: Option<&dyn Fn(LineId) -> bool>,
    fold: Option<&dyn Fn(&str) -> String>,
) -> Found {
    let lower = |s: &str| match fold {
        Some(f) => f(s),
        None => s.to_ascii_lowercase(),
    };
    let tl = translation_mode(session);
    let format = session.document().parts().format;
    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let line_refs: Vec<&SharedLine> = lines.iter().collect();

    let mut selection = session.selection().clone();
    if settings.mode == SelectMode::Select {
        selection.selected.clear();
    }

    let is_regex = settings.match_kind == SelectMatch::Regex;
    let is_exact = settings.match_kind == SelectMatch::Exact;
    let find_raw = String::from_utf8_lossy(&settings.find).into_owned();
    let find = if !settings.match_case && !is_regex {
        lower(&find_raw)
    } else {
        find_raw.clone()
    };

    let compiled = if is_regex {
        match compile_wx_regex(regex_engine, &find_raw, settings.match_case) {
            Ok(re) => Some(re),
            Err(err) => {
                return Found {
                    selection: session.selection().clone(),
                    acted: Vec::new(),
                    result: SelectLinesResult {
                        invalid_expression: Some((find_raw, err.message)),
                        ..SelectLinesResult::default()
                    },
                    lines,
                };
            }
        }
    } else {
        None
    };

    let before = if settings.mode == SelectMode::Intersect {
        std::mem::take(&mut selection.selected)
    } else {
        BTreeSet::new()
    };

    let mut result = SelectLinesResult::default();
    let by_overlap = settings.field == SelectField::Overlaps;
    let overlapping = if by_overlap {
        overlapping_lines(&line_refs, visible)
    } else {
        BTreeSet::new()
    };

    let mut acted = Vec::new();
    for line in &lines {
        if let Some(vis) = visible
            && !vis(line.id)
        {
            continue;
        }
        let found = if by_overlap {
            overlapping.contains(&line.id)
        } else {
            let txt_bytes = field_text(line, settings.field, format, tl);
            let txt = String::from_utf8_lossy(&txt_bytes);
            if !txt.is_empty() && !find.is_empty() {
                if let Some(re) = &compiled {
                    match re.find_at(&txt, 0) {
                        Ok(Some(_)) => true,
                        Ok(None) => false,
                        Err(err) => {
                            result.match_errors.push(err.to_string());
                            false
                        }
                    }
                } else {
                    let cmp = if settings.match_case {
                        txt.into_owned()
                    } else {
                        lower(&txt)
                    };
                    if is_exact {
                        cmp == find
                    } else {
                        cmp.contains(&find)
                    }
                }
            } else {
                find.is_empty() && txt.is_empty()
            }
        };

        if found == settings.with
            && ((settings.dialogues && !line.comment) || (settings.comments && line.comment))
        {
            result.found += 1;
            match settings.mode {
                SelectMode::Intersect => {
                    if before.contains(&line.id) {
                        selection.selected.insert(line.id);
                    }
                }
                SelectMode::Select | SelectMode::AddToSelection => {
                    selection.selected.insert(line.id);
                    result.count += 1;
                }
                SelectMode::Deselect => {
                    if selection.selected.remove(&line.id) {
                        result.count += 1;
                    }
                }
            }
        }
        if selection.selected.contains(&line.id) {
            acted.push(line.id);
        }
    }

    if settings.mode == SelectMode::Intersect {
        result.count = before.len().saturating_sub(selection.selected.len());
    }
    result.acted = match settings.action {
        SelectAction::None | SelectAction::Copy | SelectAction::SetAsComment => acted.len(),
        _ => selection.selected.len(),
    };
    Found {
        lines,
        selection,
        acted,
        result,
    }
}

/// What [`select_lines`] would do now, without doing it.
pub fn preview_select_lines(
    session: &DocumentSession,
    settings: &SelectLinesSettings,
    regex_engine: &dyn RegexEngine,
    visible: Option<&dyn Fn(LineId) -> bool>,
    fold: Option<&dyn Fn(&str) -> String>,
) -> SelectLinesResult {
    find_lines(session, settings, regex_engine, visible, fold).result
}

/// Runs Select Lines on one session. Hidden lines are skipped unless `visible` is `None`.
/// An invalid expression changes nothing.
pub fn select_lines(
    session: &mut DocumentSession,
    settings: &SelectLinesSettings,
    regex_engine: &dyn RegexEngine,
    visible: Option<&dyn Fn(LineId) -> bool>,
    fold: Option<&dyn Fn(&str) -> String>,
) -> Result<SelectLinesResult, CommandRefusal> {
    let Found {
        lines,
        mut selection,
        acted,
        mut result,
    } = find_lines(session, settings, regex_engine, visible, fold);
    if result.invalid_expression.is_some() {
        return Ok(result);
    }
    let tl = translation_mode(session);

    let action = settings.action;
    if matches!(action, SelectAction::Copy | SelectAction::Cut) {
        result.clipboard = Some(clipboard_rows(session.document(), &acted, tl, false));
    }

    let active_row = selection
        .active
        .and_then(|active_id| lines.iter().position(|l| l.id == active_id))
        .unwrap_or(0);

    let removes = matches!(
        action,
        SelectAction::Cut
            | SelectAction::Delete
            | SelectAction::MoveToBeginning
            | SelectAction::MoveToEnd
    );
    let doomed: Vec<LineId> = if removes {
        lines
            .iter()
            .filter(|l| selection.selected.contains(&l.id))
            .map(|l| l.id)
            .collect()
    } else {
        Vec::new()
    };
    let moves = matches!(
        action,
        SelectAction::MoveToBeginning | SelectAction::MoveToEnd
    );
    let changes = if removes {
        !doomed.is_empty()
    } else {
        action == SelectAction::SetAsComment && !acted.is_empty()
    };

    if changes {
        let moved = if moves { doomed.clone() } else { acted.clone() };
        let moved_set: BTreeSet<LineId> = moved.iter().copied().collect();
        let mut touches: BTreeSet<LineId> = doomed.iter().copied().collect();
        touches.extend(acted.iter().copied());
        let version = session.next_change_version();
        let moved_for_cmd = moved.clone();
        let moved_set_for_cmd = moved_set.clone();
        let doomed_for_cmd = doomed.clone();
        let acted_for_cmd = acted.clone();
        let command = Command::new(
            b"Selecting lines".to_vec(),
            session.revision(),
            touches,
            false,
            move |doc| {
                if action == SelectAction::SetAsComment {
                    for &id in &acted_for_cmd {
                        let Some(existing) = doc.line(id) else {
                            return false;
                        };
                        let mut updated = (**existing).clone();
                        updated.comment = true;
                        updated.edited = true;
                        updated.change_version = version;
                        if !doc.replace_line(SharedLine::new(updated)) {
                            return false;
                        }
                    }
                    return true;
                }
                for &id in &doomed_for_cmd {
                    if !(moves && moved_set_for_cmd.contains(&id)) && !doc.remove_line(id) {
                        return false;
                    }
                }
                if moves {
                    let before = if action == SelectAction::MoveToBeginning {
                        doc.lines()
                            .find(|l| !moved_set_for_cmd.contains(&l.id))
                            .map(|l| l.id)
                    } else {
                        None
                    };
                    if action == SelectAction::MoveToEnd || before.is_some() {
                        for &id in &moved_for_cmd {
                            if !doc.move_line(id, before) {
                                return false;
                            }
                        }
                    }
                    for &id in &moved_for_cmd {
                        let Some(existing) = doc.line(id) else {
                            return false;
                        };
                        let mut updated = (**existing).clone();
                        updated.change_version = version;
                        if !doc.replace_line(SharedLine::new(updated)) {
                            return false;
                        }
                    }
                }
                if doc.lines().next().is_none() {
                    let line = Line {
                        style: b"Default".into(),
                        end: TimeField::empty(DocumentTime::from_microseconds(5_000_000)),
                        ..Line::default()
                    };
                    return doc.append_line(&SharedLine::new(line)).is_some();
                }
                true
            },
        );
        session.run_keeping_marks(command)?;
        if moves {
            selection.selected = moved_set;
        } else if removes {
            selection.selected.clear();
        }
    }

    let after: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let mut active = after
        .iter()
        .copied()
        .find(|&id| selection.selected.contains(&id) && visible.is_none_or(|f| f(id)));
    if active.is_none() && !after.is_empty() {
        active = Some(after[active_row.min(after.len() - 1)]);
    }
    let after_set: BTreeSet<LineId> = after.into_iter().collect();
    selection.selected.retain(|id| after_set.contains(id));
    if let Some(active_id) = active
        && Some(active_id) != session.selection().active
        && !session.navigate_to(active_id)
    {
        return Err(CommandRefusal::InvalidDraft);
    }
    selection.active = active;
    selection.anchor = active;
    selection.extent = None;
    session.set_selection(selection);
    Ok(result)
}
