use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use hikari_document::{Command, DocumentId, DocumentSession, SubtitleDocument};
use hikari_seams::{CompiledRegex, RegexEngine};
use hikari_subtitle::{Line, LineId, LineVisibility, LockReason, Record, SectionKind, SharedLine};

use crate::case_fold::fold_char;
use crate::raw_dialogue::{
    COLUMN_ACTOR, COLUMN_EFFECT, COLUMN_STYLE, COLUMN_TEXT, RawDialogueFields, raw_dialogue_fields,
    raw_dialogue_with_field,
};
use crate::select_lines::add_recent_selection;
use crate::wx_regex::{
    compile_wx_regex, utf8_to_utf16_units, utf16_units_to_utf8, wx_regex_replace,
};

const K_CASE_SENSITIVE: i32 = 1;
const K_REG_EX: i32 = 2;
const K_START_OF_TEXT: i32 = 4;
const K_END_OF_TEXT: i32 = 8;
const K_IN_FIELD_TEXT: i32 = 16;
const K_IN_FIELD_STYLE: i32 = 64;
const K_IN_FIELD_ACTOR: i32 = 128;
const K_IN_FIELD_EFFECT: i32 = 256;
const K_IN_LINES_ALL: i32 = 512;
const K_IN_LINES_SELECTED: i32 = 1024;
const K_IN_LINES_FROM_SELECTION: i32 = 2048;
const K_SEARCH_SUBFOLDERS: i32 = 4096;
const K_SEARCH_HIDDEN_FOLDERS: i32 = 8192;
const K_SEEK_IN_COMMENTS: i32 = 1 << 14;
const K_SEEK_ONLY_IN_TEXT: i32 = 1 << 15;
const K_SEEK_ONLY_IN_TAGS: i32 = 1 << 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindScope {
    #[default]
    Document,
    OpenDocuments,
    Folder,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindField {
    #[default]
    Text,
    Style,
    Actor,
    Effect,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindLines {
    #[default]
    All,
    Selected,
    FromSelection,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindInText {
    #[default]
    All,
    OutsideTags,
    InsideTags,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindMatchAt {
    #[default]
    Anywhere,
    Start,
    End,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindReplaceSettings {
    pub scope: FindScope,
    pub replace_shown: bool,
    pub find: Vec<u8>,
    pub replace: Vec<u8>,
    pub styles: Vec<u8>,
    pub filters: Vec<u8>,
    pub folder: Vec<u8>,
    pub field: FindField,
    pub lines: FindLines,
    pub match_case: bool,
    pub regex: bool,
    pub match_at: FindMatchAt,
    pub in_text: FindInText,
    pub include_comments: bool,
    pub subfolders: bool,
    pub hidden_folders: bool,
}

/// Decodes legacy `FIND_REPLACE_OPTIONS` bits. Of several field, lines, or match-at bits the last wins;
/// outside tags wins over inside tags.
pub fn find_replace_from_options(options: i32) -> FindReplaceSettings {
    let mut s = FindReplaceSettings {
        match_case: options & K_CASE_SENSITIVE != 0,
        regex: options & K_REG_EX != 0,
        include_comments: options & K_SEEK_IN_COMMENTS != 0,
        subfolders: options & K_SEARCH_SUBFOLDERS != 0,
        hidden_folders: options & K_SEARCH_HIDDEN_FOLDERS != 0,
        ..FindReplaceSettings::default()
    };
    if options & K_START_OF_TEXT != 0 {
        s.match_at = FindMatchAt::Start;
    }
    if options & K_END_OF_TEXT != 0 {
        s.match_at = FindMatchAt::End;
    }
    if options & K_IN_FIELD_TEXT != 0 {
        s.field = FindField::Text;
    }
    if options & K_IN_FIELD_STYLE != 0 {
        s.field = FindField::Style;
    }
    if options & K_IN_FIELD_ACTOR != 0 {
        s.field = FindField::Actor;
    }
    if options & K_IN_FIELD_EFFECT != 0 {
        s.field = FindField::Effect;
    }
    if options & K_IN_LINES_ALL != 0 {
        s.lines = FindLines::All;
    }
    if options & K_IN_LINES_SELECTED != 0 {
        s.lines = FindLines::Selected;
    }
    if options & K_IN_LINES_FROM_SELECTION != 0 {
        s.lines = FindLines::FromSelection;
    }
    if options & K_SEEK_ONLY_IN_TAGS != 0 {
        s.in_text = FindInText::InsideTags;
    }
    if options & K_SEEK_ONLY_IN_TEXT != 0 {
        s.in_text = FindInText::OutsideTags;
    }
    s
}

pub fn find_replace_options(s: &FindReplaceSettings) -> i32 {
    let mut options = 0;
    if s.match_case {
        options |= K_CASE_SENSITIVE;
    }
    if s.regex {
        options |= K_REG_EX;
    }
    match s.match_at {
        FindMatchAt::Start => options |= K_START_OF_TEXT,
        FindMatchAt::End => options |= K_END_OF_TEXT,
        FindMatchAt::Anywhere => {}
    }
    options |= match s.field {
        FindField::Text => K_IN_FIELD_TEXT,
        FindField::Style => K_IN_FIELD_STYLE,
        FindField::Actor => K_IN_FIELD_ACTOR,
        FindField::Effect => K_IN_FIELD_EFFECT,
    };
    options |= match s.lines {
        FindLines::All => K_IN_LINES_ALL,
        FindLines::Selected => K_IN_LINES_SELECTED,
        FindLines::FromSelection => K_IN_LINES_FROM_SELECTION,
    };
    if s.subfolders {
        options |= K_SEARCH_SUBFOLDERS;
    }
    if s.hidden_folders {
        options |= K_SEARCH_HIDDEN_FOLDERS;
    }
    if s.include_comments {
        options |= K_SEEK_IN_COMMENTS;
    }
    match s.in_text {
        FindInText::OutsideTags => options |= K_SEEK_ONLY_IN_TEXT,
        FindInText::InsideTags => options |= K_SEEK_ONLY_IN_TAGS,
        FindInText::All => {}
    }
    options
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindResult {
    pub header: bool,
    pub text: Vec<u16>,
    pub start: usize,
    pub length: usize,
    pub document: Option<DocumentId>,
    pub path: Vec<u8>,
    pub key_line: usize,
    pub id_line: usize,
    pub translation: bool,
    pub checked: bool,
    pub visible: bool,
}

impl Default for FindResult {
    fn default() -> Self {
        Self {
            header: false,
            text: Vec::new(),
            start: 0,
            length: 0,
            document: None,
            path: Vec::new(),
            key_line: 0,
            id_line: 0,
            translation: false,
            checked: true,
            visible: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindQuestionKind {
    #[default]
    Message,
    Styles,
    NoStyles,
    ConfirmFiles,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FindQuestionInfo {
    #[default]
    None,
    NotFound,
    Replaced,
    InvalidPath,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindQuestion {
    pub kind: FindQuestionKind,
    pub text: Vec<u8>,
    pub argument: Vec<u8>,
    pub title: Vec<u8>,
    pub info: FindQuestionInfo,
    pub document: Vec<u8>,
    pub missing: Vec<Vec<u8>>,
    pub folder: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindAnswer {
    Ok,
    Yes,
    No,
    Cancel,
}

/// How [`FindReplaceHost::write_file`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileWrite {
    Written,
    /// The file's own encoding can't hold the new text.
    WrittenAsUtf8,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindLogKind {
    InvalidRegex,
    MatchError,
    LineEdited,
    CannotBackUp,
    CannotWrite,
    CannotKeepBytes,
    SavedAsUtf8,
    ReplaceHidden,
    /// `first` is the file, `second` the Lines whose matches stay because its format locks them.
    LinesLocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindLog {
    pub kind: FindLogKind,
    pub text: Vec<u8>,
    pub first: Vec<u8>,
    pub second: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindRecent {
    pub finds: Vec<Vec<u8>>,
    pub replacements: Vec<Vec<u8>>,
    pub filters: Vec<Vec<u8>>,
    pub paths: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindCount {
    pub total: usize,
    pub current: usize,
    pub lines: HashSet<LineId>,
}

/// Host callbacks used by [`FindReplace`] without coupling L0 logic to any UI toolkit.
pub trait FindReplaceHost {
    fn current_id(&self) -> Option<DocumentId>;
    fn tab_ids(&self) -> Vec<DocumentId>;
    fn tab_name(&self, id: DocumentId) -> Option<Vec<u8>>;
    fn session(&self, id: DocumentId) -> Option<&DocumentSession>;
    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession>;

    /// Whether `id` may be searched but never changed, such as the reference document.
    fn is_protected(&self, id: DocumentId) -> bool {
        self.session(id).is_some_and(DocumentSession::is_protected)
    }

    fn action_line_visible(&self, _id: DocumentId, _line: LineId) -> bool {
        true
    }

    /// Presents `question`. When `expects_answer` is `true`, returning `Some(answer)` resumes
    /// synchronously; returning `None` leaves [`FindReplace::busy`] true until [`FindReplace::answer`]
    /// is called. One-way messages pass `expects_answer = false`.
    fn ask(&mut self, question: FindQuestion, expects_answer: bool) -> Option<FindAnswer>;

    fn log_line(&mut self, _line: FindLog) {}
    fn recent_added(&mut self, _settings: &FindReplaceSettings) {}
    fn show_line(
        &mut self,
        document: DocumentId,
        line: LineId,
        keep_selection: bool,
        role: i32,
        start: usize,
        end: usize,
    );
    fn changed(&mut self, _document: DocumentId) {}
    fn finished(&mut self) {}

    fn list_files(
        &mut self,
        folder: &[u8],
        filter: &[u8],
        subfolders: bool,
        hidden: bool,
    ) -> Option<Vec<Vec<u8>>>;
    fn read_file(&mut self, path: &[u8]) -> Option<Vec<u16>>;
    fn file_exists(&mut self, path: &[u8]) -> bool;
    fn backup_file(&mut self, path: &[u8]) -> bool;
    fn write_file(&mut self, path: &[u8], text: &[u16]) -> FileWrite;

    /// Whether `path` holds bytes that reading it as text and writing it back would change.
    fn rewriting_damages(&mut self, path: &[u8]) -> bool;

    /// The Document a tab would show for `path`, a file whose text isn't its Lines' text.
    fn read_native(&mut self, _path: &[u8]) -> Option<DocumentSession> {
        None
    }
    fn write_native(&mut self, _path: &[u8], _document: &DocumentSession) -> bool {
        false
    }

    /// Opens `path` as a tab. Returning `Some(id)` completes synchronously; returning `None`
    /// leaves [`FindReplace::busy`] true until [`FindReplace::complete_open_file`] is called.
    fn open_file(&mut self, path: &[u8]) -> Option<Option<DocumentId>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    position: usize,
    length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    row: usize,
    span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindContinuation {
    Finish,
    ReplaceInitial,
    ReplaceAfterMissing,
    ReplaceFound,
}

#[derive(Debug, Clone)]
enum StylesContinuation {
    SeekLines {
        document: DocumentId,
        with_window: bool,
        done: FindContinuation,
    },
    SeekBack {
        document: DocumentId,
    },
    FindAllInCurrent {
        document: DocumentId,
    },
    FindInAllOpened,
    ReplaceAll {
        document: DocumentId,
    },
    ReplaceInAllOpened,
}

#[derive(Debug, Clone)]
enum PendingWait {
    Styles {
        found: Vec<u8>,
        next: StylesContinuation,
    },
    ConfirmFiles,
    OpenFile {
        result: FindResult,
    },
}

fn fold_case_utf16(text: &[u16]) -> Vec<u16> {
    let mut folded = Vec::with_capacity(text.len());
    for unit in char::decode_utf16(text.iter().copied()) {
        match unit {
            Ok(c) => folded.extend_from_slice(fold_char(c).encode_utf16(&mut [0; 2])),
            Err(lone) => folded.push(lone.unpaired_surrogate()),
        }
    }
    folded
}

fn to_u16(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes).encode_utf16().collect()
}

fn to_u8(units: &[u16]) -> Vec<u8> {
    String::from_utf16_lossy(units).into_bytes()
}

fn u16_to_string(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn is_ascii_space_u16(c: u16) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0d)
}

fn trim_right_u16(mut s: Vec<u16>) -> Vec<u16> {
    while s.last().is_some_and(|&c| is_ascii_space_u16(c)) {
        s.pop();
    }
    s
}

fn trim_both_u16(s: &[u16]) -> Vec<u16> {
    let start = s
        .iter()
        .position(|&c| !is_ascii_space_u16(c))
        .unwrap_or(s.len());
    let end = s[start..]
        .iter()
        .rposition(|&c| !is_ascii_space_u16(c))
        .map_or(start, |i| start + i + 1);
    s[start..end].to_vec()
}

fn mid_u16(s: &[u16], from: usize, count: Option<usize>) -> &[u16] {
    if from >= s.len() {
        return &[];
    }
    match count {
        Some(n) => &s[from..from.saturating_add(n).min(s.len())],
        None => &s[from..],
    }
}

fn find_u16(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if from > haystack.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from);
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|rel| from + rel)
}

fn replace_range_u16(target: &mut Vec<u16>, start: usize, len: usize, with: &[u16]) {
    let end = start.saturating_add(len).min(target.len());
    target.splice(start..end, with.iter().copied());
}

fn line_tokens_u16(text: &[u16]) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let j = text[i..]
            .iter()
            .position(|&c| c == b'\n' as u16)
            .map_or(text.len(), |rel| i + rel);
        if j > i {
            out.push(text[i..j].to_vec());
        }
        i = j + 1;
    }
    out
}

fn filter_tokens(filters: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = 0;
    while from < filters.len() {
        let to = filters[from..]
            .iter()
            .position(|&b| b == b';')
            .map_or(filters.len(), |rel| from + rel);
        out.push(filters[from..to].to_vec());
        from = to + 1;
    }
    out
}

// MUST KILL: is_number("") is true
fn is_number_u16(s: &[u16]) -> bool {
    s.iter().all(|&c| (b'0' as u16..=b'9' as u16).contains(&c))
}

const NATIVE: &str = "hss";

fn extension_lower(path: &[u8]) -> String {
    let s = String::from_utf8_lossy(path);
    let ext = match s.rfind('.') {
        Some(dot) => &s[dot + 1..],
        None => &s,
    };
    ext.chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect()
}

fn column_of(field: FindField) -> u32 {
    match field {
        FindField::Style => COLUMN_STYLE,
        FindField::Actor => COLUMN_ACTOR,
        FindField::Effect => COLUMN_EFFECT,
        FindField::Text => COLUMN_TEXT,
    }
}

fn raw_element(dial: &RawDialogueFields, field: FindField) -> Vec<u16> {
    match field {
        FindField::Style => to_u16(&dial.style),
        FindField::Actor => to_u16(&dial.actor),
        FindField::Effect => to_u16(&dial.effect),
        FindField::Text => to_u16(&dial.text),
    }
}

fn set_element(line: &mut Line, field: FindField, value: &[u16], translation_mode: bool) {
    match field {
        FindField::Style => {
            line.style = to_u8(value).into();
            return;
        }
        FindField::Actor => {
            line.actor = to_u8(value);
            return;
        }
        FindField::Effect => {
            line.effect = to_u8(value);
            return;
        }
        FindField::Text => {}
    }
    if translation_mode && let Some(nl) = value.iter().position(|&c| c == b'\n' as u16) {
        line.text = to_u8(&value[..nl]);
        line.set_translation(to_u8(&value[nl + 1..]));
    } else {
        line.text = to_u8(value);
    }
}

fn translation_mode(session: &DocumentSession) -> bool {
    session.document().script_info(b"TLMode") == Some(b"Yes")
}

fn row_of(session: &DocumentSession, id: Option<LineId>) -> usize {
    let Some(id) = id else {
        return 0;
    };
    session
        .document()
        .lines()
        .position(|l| l.id == id)
        .unwrap_or(0)
}

fn first_selection(session: &DocumentSession) -> Option<usize> {
    let mut hidden = None;
    for (i, line) in session.document().lines().enumerate() {
        if !session.selection().selected.contains(&line.id) {
            continue;
        }
        if line.visibility != LineVisibility::Hidden {
            return Some(i);
        }
        if hidden.is_none() {
            hidden = Some(i);
        }
    }
    hidden
}

fn shown_row(session: &DocumentSession, row: usize) -> usize {
    session
        .document()
        .lines()
        .take(row)
        .filter(|l| l.visibility != LineVisibility::Hidden)
        .count()
}

fn has_style(document: &SubtitleDocument, name: &[u8]) -> bool {
    for section in document.parts().sections.iter() {
        if section.kind != SectionKind::Styles {
            continue;
        }
        for record in section.records.iter() {
            if let Record::Style(style) = record
                && style.name.as_slice() == name
            {
                return true;
            }
        }
    }
    false
}

fn replace_once_bytes(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if let Some(pos) = text.windows(from.len()).position(|w| w == from) {
        let mut out = Vec::with_capacity(text.len() - from.len() + to.len());
        out.extend_from_slice(&text[..pos]);
        out.extend_from_slice(to);
        out.extend_from_slice(&text[pos + from.len()..]);
        out
    } else {
        text.to_vec()
    }
}

fn without_cr_u16(line: &[u16]) -> &[u16] {
    line.strip_suffix(&[b'\r' as u16]).unwrap_or(line)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Ass,
    Srt,
    Native,
    Other,
    KeepsItsBytes,
}

impl FileKind {
    fn of(path: &[u8]) -> Self {
        match extension_lower(path).as_str() {
            "ass" => Self::Ass,
            "srt" => Self::Srt,
            NATIVE => Self::Native,
            "txt" => Self::KeepsItsBytes,
            _ => Self::Other,
        }
    }
}

/// Whether Replace in files changes only the found text of `path` and leaves every other byte as it is.
pub fn replace_keeps_file_bytes(path: &[u8]) -> bool {
    FileKind::of(path) == FileKind::KeepsItsBytes
}

struct FilePiece {
    blank: bool,
    token: Vec<u16>,
    raw: Vec<u16>,
    line_end: Vec<u16>,
}

impl FilePiece {
    fn searched_text(
        &self,
        dialogue: &RawDialogueFields,
        field: FindField,
        kind: FileKind,
    ) -> Vec<u16> {
        let text = raw_element(dialogue, field);
        if kind == FileKind::KeepsItsBytes && !self.token.ends_with(&text) {
            return self.token.clone();
        }
        text
    }

    fn with_text_in_place(&self, searched: &[u16], value: &[u16]) -> Vec<u16> {
        let text_start = self.token.len() - searched.len();
        [
            &self.raw[..text_start],
            value,
            &self.raw[self.token.len()..],
            &self.line_end,
        ]
        .concat()
    }
}

fn file_pieces(text: &[u16], kind: FileKind) -> Vec<FilePiece> {
    let srt = kind == FileKind::Srt;
    let crlf = [b'\r' as u16, b'\n' as u16];
    let mut out = Vec::new();
    if srt {
        let tokens = line_tokens_u16(text);
        let mut token = Vec::new();
        let mut raw = Vec::new();
        let mut next = 0;
        while next < tokens.len() {
            let t = &tokens[next];
            next += 1;
            let no_more = next >= tokens.len();
            if is_number_u16(t) || no_more {
                if no_more {
                    token.extend_from_slice(t);
                    token.extend_from_slice(&crlf);
                    raw.extend_from_slice(without_cr_u16(t));
                    raw.extend_from_slice(&crlf);
                }
                if token.is_empty() {
                    continue;
                }
                out.push(FilePiece {
                    blank: false,
                    token: trim_right_u16(std::mem::take(&mut token)),
                    raw: trim_right_u16(std::mem::take(&mut raw)),
                    line_end: crlf.to_vec(),
                });
            } else {
                token.extend_from_slice(t);
                token.extend_from_slice(&crlf);
                raw.extend_from_slice(without_cr_u16(t));
                raw.extend_from_slice(&crlf);
            }
        }
        return out;
    }
    let mut i = 0;
    while i < text.len() {
        let j = text[i..]
            .iter()
            .position(|&c| c == b'\n' as u16)
            .map_or(text.len(), |rel| i + rel);
        let line = &text[i..j];
        let raw = without_cr_u16(line);
        let next = (j + 1).min(text.len());
        out.push(FilePiece {
            blank: line.is_empty(),
            token: trim_right_u16(line.to_vec()),
            raw: raw.to_vec(),
            line_end: if kind == FileKind::KeepsItsBytes {
                text[i + raw.len()..next].to_vec()
            } else {
                crlf.to_vec()
            },
        });
        i = next;
    }
    out
}

fn changed_piece(
    piece: &FilePiece,
    kind: FileKind,
    column: u32,
    searched: &[u16],
    value: &[u16],
) -> Vec<u16> {
    if kind == FileKind::KeepsItsBytes {
        return piece.with_text_in_place(searched, value);
    }
    let crlf = [b'\r' as u16, b'\n' as u16];
    let arrow = to_u16(b" --> ");
    if kind == FileKind::Srt {
        let mut lines = Vec::new();
        let mut i = 0;
        while i <= piece.raw.len() {
            let j = find_u16(&piece.raw, &crlf, i).unwrap_or(piece.raw.len());
            lines.push(&piece.raw[i..j]);
            i = j + 2;
        }
        let mut time_line = 0;
        while time_line < lines.len() && find_u16(lines[time_line], &arrow, 0).is_none() {
            time_line += 1;
        }
        if time_line > 0 && time_line < lines.len() {
            let mut kept = Vec::new();
            let mut rest = Vec::new();
            for (idx, &line) in lines.iter().enumerate().take(time_line) {
                if idx > 0 || !is_number_u16(line) {
                    kept.extend_from_slice(line);
                    kept.extend_from_slice(&crlf);
                }
            }
            for (idx, &line) in lines.iter().enumerate().skip(time_line) {
                rest.extend_from_slice(line);
                if idx + 1 < lines.len() {
                    rest.extend_from_slice(&crlf);
                }
            }
            let replaced = raw_dialogue_with_field(&to_u8(&rest), column, &to_u8(value));
            kept.extend_from_slice(&to_u16(&replaced));
            return kept;
        }
    }
    to_u16(&raw_dialogue_with_field(
        &to_u8(&piece.token),
        column,
        &to_u8(value),
    ))
}

fn ass_events_start(text: &[u16]) -> Option<usize> {
    let d = find_u16(text, &to_u16(b"Dialogue:"), 0);
    let c = find_u16(text, &to_u16(b"Comment:"), 0);
    match (d, c) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    }
}

fn log_file(host: &mut dyn FindReplaceHost, kind: FindLogKind, message: &str, path: &[u8]) {
    host.log_line(FindLog {
        kind,
        text: [message.as_bytes(), path, b"."].concat(),
        first: path.to_vec(),
        second: Vec::new(),
    });
}

fn backed_up(host: &mut dyn FindReplaceHost, path: &[u8]) -> bool {
    let copied = host.backup_file(path);
    if !copied {
        log_file(host, FindLogKind::CannotBackUp, "Cannot back up ", path);
    }
    copied
}

fn written(host: &mut dyn FindReplaceHost, path: &[u8], text: &[u16]) -> bool {
    let write = host.write_file(path, text);
    match write {
        FileWrite::Written => {}
        FileWrite::WrittenAsUtf8 => {
            log_file(host, FindLogKind::SavedAsUtf8, "Saved as UTF-8 ", path);
        }
        FileWrite::Failed => log_file(host, FindLogKind::CannotWrite, "Cannot write ", path),
    }
    write != FileWrite::Failed
}

fn safe_to_rewrite(host: &mut dyn FindReplaceHost, path: &[u8]) -> bool {
    let damages = host.rewriting_damages(path);
    if damages {
        log_file(
            host,
            FindLogKind::CannotKeepBytes,
            "Cannot keep every byte of ",
            path,
        );
    }
    !damages
}

fn lines_of(w: &FindReplaceSettings) -> FindLines {
    if w.scope == FindScope::Document {
        w.lines
    } else {
        FindLines::All
    }
}

fn crlf_u16(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    for (i, &c) in text.iter().enumerate() {
        if c == b'\n' as u16 && (i == 0 || text[i - 1] != b'\r' as u16) {
            out.push(b'\r' as u16);
        }
        out.push(c);
    }
    out
}

fn find_bytes_ascii_ci(haystack: &[u8], needle_lower: &[u8], from: usize) -> Option<usize> {
    if needle_lower.is_empty() {
        return (from <= haystack.len()).then_some(from);
    }
    if from >= haystack.len() || needle_lower.len() > haystack.len() - from {
        return None;
    }
    let first_lo = needle_lower[0];
    let first_hi = first_lo.to_ascii_uppercase();
    let rest = &needle_lower[1..];
    let limit = haystack.len() - needle_lower.len() + 1;
    let mut i = from;
    while i < limit {
        let rel = if first_lo == first_hi {
            memchr::memchr(first_lo, &haystack[i..limit])?
        } else {
            memchr::memchr2(first_lo, first_hi, &haystack[i..limit])?
        };
        let pos = i + rel;
        if haystack[pos + 1..pos + needle_lower.len()].eq_ignore_ascii_case(rest) {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

/// Stateful Find and Replace engine covering Document, Open Documents, and Folder scopes.
pub struct FindReplace {
    engine: Arc<dyn RegexEngine>,
    recent: FindRecent,
    window: FindReplaceSettings,
    pending: Option<PendingWait>,
    quiet: bool,

    line_position: usize,
    reprow: usize,
    text_position: usize,
    findstart: Option<usize>,
    findend: Option<usize>,
    last_active: usize,
    oldfind: Vec<u16>,
    fromstart: bool,
    was_reset_to_start: bool,
    was_ignored: bool,
    styles_as_text: Vec<u16>,

    match_valid: bool,
    match_document: Option<DocumentId>,
    match_line: Option<LineId>,
    match_text: Vec<u16>,

    field: FindField,
    match_case: bool,
    reg_ex: bool,
    start_line: bool,
    end_line: bool,
    skip_comments: bool,
    only_text: bool,
    only_option: bool,
    all_lines: bool,
    selected_lines: bool,
    find_string: Vec<u16>,
    replace_string: Vec<u16>,
    regex: Option<Box<dyn CompiledRegex>>,
    pattern_error: Vec<u16>,

    results: Vec<FindResult>,
    results_shown: bool,
    // MUST KILL: set by a files search, never cleared
    results_in_files: bool,
    replace_checked_enabled: bool,
    results_reg_ex: bool,
    results_match_case: bool,
    results_need_prefix: bool,
    results_find_string: Vec<u16>,
}

impl FindReplace {
    pub fn new(engine: Arc<dyn RegexEngine>) -> Self {
        Self {
            engine,
            recent: FindRecent::default(),
            window: FindReplaceSettings::default(),
            pending: None,
            quiet: false,
            line_position: 0,
            reprow: 0,
            text_position: 0,
            findstart: None,
            findend: None,
            last_active: 0,
            oldfind: Vec::new(),
            fromstart: true,
            was_reset_to_start: false,
            was_ignored: false,
            styles_as_text: Vec::new(),
            match_valid: false,
            match_document: None,
            match_line: None,
            match_text: Vec::new(),
            field: FindField::Text,
            match_case: false,
            reg_ex: false,
            start_line: false,
            end_line: false,
            skip_comments: true,
            only_text: false,
            only_option: false,
            all_lines: false,
            selected_lines: false,
            find_string: Vec::new(),
            replace_string: Vec::new(),
            regex: None,
            pattern_error: Vec::new(),
            results: Vec::new(),
            results_shown: false,
            results_in_files: false,
            replace_checked_enabled: true,
            results_reg_ex: false,
            results_match_case: false,
            results_need_prefix: false,
            results_find_string: Vec::new(),
        }
    }

    pub fn set_recent(&mut self, mut recent: FindRecent) {
        for list in [
            &mut recent.finds,
            &mut recent.replacements,
            &mut recent.filters,
            &mut recent.paths,
        ] {
            if list.len() > 20 {
                list.truncate(20);
            }
        }
        self.recent = recent;
    }

    pub fn recent(&self) -> &FindRecent {
        &self.recent
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn window(&self) -> &FindReplaceSettings {
        &self.window
    }

    pub fn reset(&mut self) {
        self.fromstart = true;
    }

    pub fn selection_adopted(&mut self) {
        self.text_position = 0;
        self.line_position = 0;
    }

    pub fn last_start(&self) -> isize {
        self.findstart.map_or(-1, |v| v as isize)
    }

    pub fn last_end(&self) -> isize {
        self.findend.map_or(-1, |v| v as isize)
    }

    pub fn results(&self) -> &[FindResult] {
        &self.results
    }

    pub fn results_shown(&self) -> bool {
        self.results_shown
    }

    pub fn can_replace_checked(&self) -> bool {
        self.replace_checked_enabled
    }

    fn raw_field_bytes<'a>(&self, line: &'a Line, tl: bool) -> Option<&'a [u8]> {
        match self.field {
            FindField::Style => Some(line.style.as_slice()),
            FindField::Actor => Some(line.actor.as_slice()),
            FindField::Effect => Some(line.effect.as_slice()),
            FindField::Text => {
                (!(tl && !line.translation().is_empty())).then_some(line.text.as_slice())
            }
        }
    }

    fn element(&self, line: &Line, tl: bool) -> Vec<u16> {
        match self.field {
            FindField::Style => return to_u16(&line.style),
            FindField::Actor => return to_u16(&line.actor),
            FindField::Effect => return to_u16(&line.effect),
            FindField::Text => {}
        }
        let mut out = to_u16(&line.text);
        if tl && !line.translation().is_empty() {
            out.push(b'\n' as u16);
            out.extend_from_slice(&to_u16(line.translation()));
        }
        out
    }

    fn begin(&mut self, window: Option<&FindReplaceSettings>) -> bool {
        if self.busy() {
            return false;
        }
        if let Some(w) = window {
            self.window = w.clone();
        }
        true
    }

    fn tell(&self, host: &mut dyn FindReplaceHost, question: FindQuestion) {
        let _ = host.ask(question, false);
    }

    fn compile(&mut self, host: &mut dyn FindReplaceHost, pattern: &[u16]) -> bool {
        self.pattern_error.clear();
        let pattern_str = u16_to_string(pattern);
        match compile_wx_regex(self.engine.as_ref(), &pattern_str, self.match_case) {
            Ok(re) => {
                self.regex = Some(re);
                true
            }
            Err(err) => {
                self.pattern_error = err.message.encode_utf16().collect();
                if !self.quiet {
                    let pat_u8 = to_u8(pattern);
                    let msg_u8 = err.message.into_bytes();
                    let formatted = replace_once_bytes(
                        &replace_once_bytes(b"Invalid regular expression '%1': %2", b"%1", &pat_u8),
                        b"%2",
                        &msg_u8,
                    );
                    host.log_line(FindLog {
                        kind: FindLogKind::InvalidRegex,
                        text: formatted,
                        first: pat_u8,
                        second: msg_u8,
                    });
                }
                self.regex = None;
                false
            }
        }
    }

    fn search_with_logs(&self, logs: &mut Vec<FindLog>, text: &[u16]) -> Option<Span> {
        let re = self.regex.as_ref()?;
        let s = u16_to_string(text);
        match re.find_at(&s, 0) {
            Ok(Some(m)) => {
                let start = utf8_to_utf16_units(&s, m.range.start);
                let end = utf8_to_utf16_units(&s, m.range.end);
                Some(Span {
                    position: start,
                    length: end.saturating_sub(start),
                })
            }
            Ok(None) => None,
            Err(err) => {
                if !self.quiet {
                    let msg = err.to_string().into_bytes();
                    let mut full = b"Failed to find match for regular expression: ".to_vec();
                    full.extend_from_slice(&msg);
                    logs.push(FindLog {
                        kind: FindLogKind::MatchError,
                        text: full,
                        first: msg,
                        second: Vec::new(),
                    });
                }
                None
            }
        }
    }

    fn search(&self, host: &mut dyn FindReplaceHost, text: &[u16]) -> Option<Span> {
        let mut logs = Vec::new();
        let res = self.search_with_logs(&mut logs, text);
        for log in logs {
            host.log_line(log);
        }
        res
    }

    fn regex_replace(
        &self,
        host: &mut dyn FindReplaceHost,
        text: &mut Vec<u16>,
        replacement: &[u16],
        max_matches: usize,
    ) -> usize {
        let Some(re) = self.regex.as_ref() else {
            return 0;
        };
        let subject = u16_to_string(text);
        let rep = u16_to_string(replacement);
        let (out, count, err) = wx_regex_replace(re.as_ref(), &subject, &rep, max_matches);
        if let Some(err) = err {
            let msg = err.to_string().into_bytes();
            let mut full = b"Failed to find match for regular expression: ".to_vec();
            full.extend_from_slice(&msg);
            host.log_line(FindLog {
                kind: FindLogKind::MatchError,
                text: full,
                first: msg,
                second: Vec::new(),
            });
        }
        *text = out.encode_utf16().collect();
        count
    }

    fn update_values(&mut self, host: &mut dyn FindReplaceHost, w: &FindReplaceSettings) -> bool {
        let lines = lines_of(w);
        self.field = w.field;
        self.match_case = w.match_case;
        self.reg_ex = w.regex;
        self.start_line = w.match_at == FindMatchAt::Start;
        self.end_line = w.match_at == FindMatchAt::End;
        self.skip_comments = !w.include_comments;
        self.only_text = w.in_text == FindInText::OutsideTags;
        self.only_option = w.in_text != FindInText::All;
        self.all_lines = lines == FindLines::All;
        self.selected_lines = lines == FindLines::Selected;
        self.find_string = to_u16(&w.find);
        self.replace_string = if w.replace_shown {
            to_u16(&w.replace)
        } else {
            Vec::new()
        };
        if self.start_line && self.reg_ex {
            let mut prefixed = vec![b'^' as u16];
            prefixed.extend_from_slice(&self.find_string);
            self.find_string = prefixed;
        }
        if self.end_line && self.reg_ex {
            if self.find_string.is_empty() {
                self.find_string = to_u16(b"^(.*)$");
                let mut prefixed = to_u16(b"\\1");
                prefixed.extend_from_slice(&self.replace_string);
                self.replace_string = prefixed;
            } else {
                self.find_string.push(b'$' as u16);
            }
        }
        let pattern = self.find_string.clone();
        self.reg_ex && !self.compile(host, &pattern)
    }

    fn keep_finding(&self, text: &[u16], text_pos: usize) -> bool {
        let mut find_start = false;
        let len = text.len();
        if len > 0 {
            let mut i = if text_pos >= len { len - 1 } else { text_pos };
            loop {
                if text[i] == b'}' as u16 {
                    if self.end_line && i == len - 1 {
                        find_start = true;
                    }
                    break;
                }
                if text[i] == b'{' as u16 {
                    find_start = true;
                    break;
                }
                if i == 0 {
                    break;
                }
                i -= 1;
            }
        }
        if !self.only_text && find_start {
            return true;
        }
        self.only_text && !find_start
    }

    fn add_recent(&mut self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) {
        let finds = std::mem::take(&mut self.recent.finds);
        self.recent.finds = add_recent_selection(finds, &window.find);
        if window.replace_shown {
            let reps = std::mem::take(&mut self.recent.replacements);
            self.recent.replacements = add_recent_selection(reps, &window.replace);
        }
        if window.scope == FindScope::Folder {
            let filters = std::mem::take(&mut self.recent.filters);
            self.recent.filters = add_recent_selection(filters, &window.filters);
            let paths = std::mem::take(&mut self.recent.paths);
            self.recent.paths = add_recent_selection(paths, &window.folder);
        }
        host.recent_added(window);
    }

    fn check_styles(
        &mut self,
        host: &mut dyn FindReplaceHost,
        document: DocumentId,
        next: StylesContinuation,
    ) {
        let Some(session) = host.session(document) else {
            self.resume_styles(host, true, next);
            return;
        };
        let doc_name = host.tab_name(document).unwrap_or_default();
        self.styles_as_text = to_u16(&self.window.styles);
        if self.styles_as_text.is_empty() {
            self.resume_styles(host, false, next);
            return;
        }
        let mut not_found = Vec::new();
        let mut found = Vec::new();
        let mut missing = Vec::new();
        let all = self.window.styles.clone();
        let mut from = 0;
        while from < all.len() {
            let to = all[from..]
                .iter()
                .position(|&b| b == b',')
                .map_or(all.len(), |rel| from + rel);
            if to > from {
                let name = &all[from..to];
                if has_style(session.document(), name) {
                    found.extend_from_slice(name);
                    found.push(b',');
                } else {
                    not_found.extend_from_slice(name);
                    not_found.extend_from_slice(b", ");
                    missing.push(name.to_vec());
                }
            }
            from = to + 1;
        }
        if (not_found.is_empty() || self.was_ignored) && !found.is_empty() {
            self.wrap_styles();
            self.resume_styles(host, false, next);
            return;
        }
        if !not_found.is_empty() {
            not_found.pop();
        }
        let question = if found.is_empty() {
            FindQuestion {
                kind: FindQuestionKind::NoStyles,
                text: b"None of the selected styles exist in the subtitles being searched,\nso nothing will be found.\nWhat would you like to do?".to_vec(),
                argument: Vec::new(),
                title: b"Confirmation".to_vec(),
                info: FindQuestionInfo::None,
                document: doc_name,
                missing: Vec::new(),
                folder: Vec::new(),
            }
        } else {
            let text = replace_once_bytes(
                b"Styles named \"%s\" do not exist in the subtitles being searched,\nwhich may significantly reduce the number of search results.\nWhat would you like to do?",
                b"%s",
                &not_found,
            );
            FindQuestion {
                kind: FindQuestionKind::Styles,
                text,
                argument: not_found,
                title: b"Confirmation".to_vec(),
                info: FindQuestionInfo::None,
                document: doc_name,
                missing,
                folder: Vec::new(),
            }
        };
        self.pending = Some(PendingWait::Styles { found, next });
        if let Some(ans) = host.ask(question, true) {
            self.answer(host, ans);
        }
    }

    fn wrap_styles(&mut self) {
        if !self.styles_as_text.is_empty() && !self.styles_as_text.starts_with(&[b',' as u16]) {
            let mut wrapped = Vec::with_capacity(self.styles_as_text.len() + 2);
            wrapped.push(b',' as u16);
            wrapped.extend_from_slice(&self.styles_as_text);
            wrapped.push(b',' as u16);
            self.styles_as_text = wrapped;
        }
    }

    /// Delivers the user's answer to a pending asynchronous question.
    pub fn answer(&mut self, host: &mut dyn FindReplaceHost, answer: FindAnswer) {
        let Some(wait) = self.pending.take() else {
            return;
        };
        match wait {
            PendingWait::Styles { found, next } => {
                match answer {
                    FindAnswer::Ok => {
                        let mut wrapped = vec![b',' as u16];
                        wrapped.extend_from_slice(&to_u16(&found));
                        self.styles_as_text = wrapped;
                        let mut kept = found;
                        kept.pop();
                        self.window.styles = kept;
                    }
                    FindAnswer::Yes => {
                        self.styles_as_text.clear();
                        self.window.styles.clear();
                    }
                    FindAnswer::No => {
                        self.was_ignored = true;
                    }
                    FindAnswer::Cancel => {
                        self.resume_styles(host, true, next);
                        return;
                    }
                }
                self.wrap_styles();
                self.resume_styles(host, false, next);
            }
            PendingWait::ConfirmFiles => {
                if answer == FindAnswer::Yes {
                    self.find_replace_in_files(host, false);
                }
                host.finished();
            }
            PendingWait::OpenFile { .. } => {
                self.pending = Some(wait);
            }
        }
    }

    /// Completes an asynchronous [`FindReplaceHost::open_file`] triggered by [`Self::show_result`].
    pub fn complete_open_file(
        &mut self,
        host: &mut dyn FindReplaceHost,
        document: Option<DocumentId>,
    ) {
        let Some(PendingWait::OpenFile { result }) = self.pending.take() else {
            return;
        };
        if let Some(id) = document
            && host.session(id).is_some()
        {
            self.show_result_in(host, id, &result);
        }
    }

    fn resume_styles(
        &mut self,
        host: &mut dyn FindReplaceHost,
        cancelled: bool,
        next: StylesContinuation,
    ) {
        match next {
            StylesContinuation::SeekLines {
                document,
                with_window,
                done,
            } => {
                if cancelled {
                    self.finish_find(host, false, done);
                } else {
                    self.seek_lines(host, document, with_window, done);
                }
            }
            StylesContinuation::SeekBack { document } => {
                if cancelled {
                    host.finished();
                } else {
                    let found = self.seek_back(host, document);
                    self.end_find(host, true, found, FindContinuation::Finish);
                }
            }
            StylesContinuation::FindAllInCurrent { document } => {
                let w = self.window.clone();
                if cancelled || host.session(document).is_none() || self.update_values(host, &w) {
                    host.finished();
                    return;
                }
                let lines = lines_of(&self.window);
                self.find_all_in_tab(
                    host,
                    document,
                    lines == FindLines::All,
                    lines == FindLines::Selected,
                );
                self.results_reg_ex = self.reg_ex;
                self.results_match_case = self.match_case;
                self.results_need_prefix =
                    self.end_line && self.reg_ex && self.find_string.is_empty();
                self.results_find_string = self.find_string.clone();
                self.results_shown = true;
                let w = self.window.clone();
                self.add_recent(host, &w);
                host.finished();
            }
            StylesContinuation::FindInAllOpened => {
                let w = self.window.clone();
                if cancelled || self.update_values(host, &w) {
                    host.finished();
                    return;
                }
                let lines = lines_of(&self.window);
                for id in host.tab_ids() {
                    if host.session(id).is_some() {
                        self.find_all_in_tab(
                            host,
                            id,
                            lines == FindLines::All,
                            lines == FindLines::Selected,
                        );
                    }
                }
                self.results_need_prefix =
                    self.end_line && self.reg_ex && self.find_string.is_empty();
                self.results_reg_ex = self.reg_ex;
                self.results_match_case = self.match_case;
                self.results_find_string = self.find_string.clone();
                self.results_shown = true;
                let w = self.window.clone();
                self.add_recent(host, &w);
                host.finished();
            }
            StylesContinuation::ReplaceAll { document } => {
                if cancelled || host.session(document).is_none() {
                    host.finished();
                    return;
                }
                let lines = lines_of(&self.window);
                let total = self.replace_all_in_tab(
                    host,
                    document,
                    lines == FindLines::All,
                    lines == FindLines::Selected,
                );
                let num = total.to_string().into_bytes();
                let mut msg = b"Replaced ".to_vec();
                msg.extend_from_slice(&num);
                msg.extend_from_slice(b" times.");
                self.tell(
                    host,
                    FindQuestion {
                        kind: FindQuestionKind::Message,
                        text: msg,
                        argument: num,
                        title: b"Find and Replace".to_vec(),
                        info: FindQuestionInfo::Replaced,
                        ..FindQuestion::default()
                    },
                );
                let w = self.window.clone();
                self.add_recent(host, &w);
                host.finished();
            }
            StylesContinuation::ReplaceInAllOpened => {
                if cancelled {
                    host.finished();
                    return;
                }
                let mut total = 0;
                let lines = lines_of(&self.window);
                for id in host.tab_ids() {
                    if host.session(id).is_none() || host.is_protected(id) {
                        continue;
                    }
                    let w = self.window.clone();
                    if self.update_values(host, &w) {
                        host.finished();
                        return;
                    }
                    total += self.replace_all_in_tab(
                        host,
                        id,
                        lines == FindLines::All,
                        lines == FindLines::Selected,
                    );
                }
                let num = total.to_string().into_bytes();
                let mut msg = b"Replaced ".to_vec();
                msg.extend_from_slice(&num);
                msg.extend_from_slice(b" times.");
                self.tell(
                    host,
                    FindQuestion {
                        kind: FindQuestionKind::Message,
                        text: msg,
                        argument: num,
                        title: b"Find and Replace".to_vec(),
                        info: FindQuestionInfo::Replaced,
                        ..FindQuestion::default()
                    },
                );
                let w = self.window.clone();
                self.add_recent(host, &w);
                host.finished();
            }
        }
    }

    pub fn find(&mut self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) {
        if !self.begin(Some(window)) {
            return;
        }
        self.run_find(host, true, FindContinuation::Finish);
    }

    pub fn find_next(&mut self, host: &mut dyn FindReplaceHost) {
        if !self.begin(None) {
            return;
        }
        if self.find_string.is_empty() {
            host.finished();
            return;
        }
        self.run_find(host, false, FindContinuation::Finish);
    }

    fn run_find(
        &mut self,
        host: &mut dyn FindReplaceHost,
        with_window: bool,
        done: FindContinuation,
    ) {
        self.was_reset_to_start = false;
        if with_window && self.window.scope == FindScope::Folder {
            self.finish_find(host, false, done);
            return;
        }
        let Some(doc_id) = host.current_id() else {
            self.finish_find(host, false, done);
            return;
        };
        if host.session(doc_id).is_none() {
            self.finish_find(host, false, done);
            return;
        }
        if with_window {
            let w = self.window.clone();
            if self.update_values(host, &w) {
                self.finish_find(host, false, done);
                return;
            }
        }
        if self.find_string != self.oldfind {
            self.fromstart = true;
            self.oldfind = self.find_string.clone();
        }
        if let Some(session) = host.session(doc_id) {
            let active_row = row_of(session, session.selection().active);
            if !self.fromstart && self.last_active != active_row {
                self.last_active = active_row;
            }
        }
        self.seek_from_start(host, doc_id, with_window, done);
    }

    fn seek_from_start(
        &mut self,
        host: &mut dyn FindReplaceHost,
        document: DocumentId,
        with_window: bool,
        done: FindContinuation,
    ) {
        let Some(session) = host.session(document) else {
            self.finish_find(host, false, done);
            return;
        };
        if self.fromstart {
            let first = first_selection(session);
            self.line_position = if !self.all_lines {
                first.unwrap_or(0)
            } else {
                0
            };
            self.text_position = 0;
        }
        if !with_window {
            self.seek_lines(host, document, with_window, done);
            return;
        }
        self.check_styles(
            host,
            document,
            StylesContinuation::SeekLines {
                document,
                with_window,
                done,
            },
        );
    }

    fn next_in(&self, host: &mut dyn FindReplaceHost, text: &[u16], from: usize) -> Option<Span> {
        let (folded, find) = (self.folded(text), self.folded(&self.find_string));
        self.next_in_folded(host, text, (&folded, &find), from)
    }

    fn next_in_folded(
        &self,
        host: &mut dyn FindReplaceHost,
        text: &[u16],
        (folded, find): (&[u16], &[u16]),
        mut from: usize,
    ) -> Option<Span> {
        if !(self.start_line || self.end_line) && (find.is_empty() || text.is_empty()) {
            return (find.is_empty() && text.is_empty()).then_some(Span {
                position: 0,
                length: 0,
            });
        }
        if self.reg_ex {
            let span = self.search(host, mid_u16(text, from, None))?;
            return Some(Span {
                position: span.position + from,
                length: span.length,
            });
        }
        if self.start_line && folded.starts_with(find) {
            from = 0;
        }
        // MUST KILL: with Beginning of text the plain search below runs too
        let position = if self.end_line {
            folded.ends_with(find).then(|| folded.len() - find.len())
        } else {
            find_u16(folded, find, from)
        }?;
        Some(Span {
            position,
            length: find.len(),
        })
    }

    /// What plain search compares; expressions see the text as it is.
    fn folded<'t>(&self, text: &'t [u16]) -> Cow<'t, [u16]> {
        if self.match_case || self.reg_ex {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(fold_case_utf16(text))
        }
    }

    fn eligible(&self, session: &DocumentSession, line: &Line) -> bool {
        if line.visibility == LineVisibility::Hidden || (self.skip_comments && line.comment) {
            return false;
        }
        let styles = !self.styles_as_text.is_empty();
        if !styles && !self.selected_lines {
            return true;
        }
        if styles {
            let mut needle = vec![b',' as u16];
            needle.extend_from_slice(&to_u16(&line.style));
            needle.push(b',' as u16);
            if find_u16(&self.styles_as_text, &needle, 0).is_some() {
                return true;
            }
        }
        self.selected_lines && session.selection().selected.contains(&line.id)
    }

    fn places(&self, host: &mut dyn FindReplaceHost, document: DocumentId) -> Vec<Place> {
        let mut out = Vec::new();
        let Some(session) = host.session(document) else {
            return out;
        };
        let tl = translation_mode(session);
        let first = first_selection(session);
        let start_row = if !self.all_lines {
            first.unwrap_or(0)
        } else {
            0
        };
        let eligible_texts: Vec<(usize, Vec<u16>)> = session
            .document()
            .lines()
            .enumerate()
            .skip(start_row)
            .filter(|(_, line)| self.eligible(session, line))
            .map(|(row, line)| (row, self.element(line, tl)))
            .collect();
        let find = self.folded(&self.find_string);
        for (row, text) in eligible_texts {
            let folded = self.folded(&text);
            let mut from = 0_usize;
            while let Some(span) = self.next_in_folded(host, &text, (&folded, &find), from) {
                if self.only_option && !self.keep_finding(&text, span.position) {
                    break;
                }
                out.push(Place { row, span });
                let end = span.position + span.length.max(1);
                if end > text.len() || (span.length > 0 && end == text.len()) || self.start_line {
                    break;
                }
                from = end;
            }
        }
        out
    }

    fn current_place(&self, document: DocumentId, session: &DocumentSession) -> Option<Place> {
        let match_line = self.match_line?;
        let findstart = self.findstart?;
        let findend = self.findend?;
        if self.match_document != Some(document) || self.find_string != self.oldfind {
            return None;
        }
        let row = session
            .document()
            .lines()
            .position(|l| l.id == match_line)?;
        Some(Place {
            row,
            span: Span {
                position: findstart,
                length: findend.saturating_sub(findstart),
            },
        })
    }

    fn select_match(
        &mut self,
        host: &mut dyn FindReplaceHost,
        document: DocumentId,
        row: usize,
        text: Vec<u16>,
        span: Span,
    ) {
        let Some(session) = host.session(document) else {
            return;
        };
        let Some(line) = session.document().lines().nth(row) else {
            return;
        };
        let line_id = line.id;
        let tl = translation_mode(session);
        self.line_position = row;
        self.text_position = span.position + span.length;
        self.findstart = Some(span.position);
        self.findend = Some(self.text_position);
        self.last_active = row;
        self.reprow = row;
        self.match_valid = true;
        self.match_document = Some(document);
        self.match_line = Some(line_id);
        let mut role = -1;
        let mut start = span.position;
        let mut end = self.text_position;
        if self.field == FindField::Text {
            if tl && let Some(nl) = text.iter().position(|&c| c == b'\n' as u16) {
                if span.position > nl {
                    role = 1;
                    start = span.position - nl - 1;
                    end = self.text_position - nl - 1;
                } else {
                    role = 0;
                }
            } else {
                role = 1;
            }
        } else if self.field == FindField::Actor {
            role = 2;
        } else if self.field == FindField::Effect {
            role = 3;
        }
        if self.text_position >= text.len() || self.start_line {
            self.line_position += 1;
            self.text_position = 0;
        }
        self.match_text = text;
        host.show_line(document, line_id, self.selected_lines, role, start, end);
    }

    fn seek_lines(
        &mut self,
        host: &mut dyn FindReplaceHost,
        document: DocumentId,
        with_window: bool,
        done: FindContinuation,
    ) {
        if host.current_id() != Some(document) {
            self.finish_find(host, false, done);
            return;
        }
        let Some(session) = host.session(document) else {
            self.finish_find(host, false, done);
            return;
        };
        let tl = translation_mode(session);
        let candidates: Vec<(usize, Option<Vec<u16>>)> = session
            .document()
            .lines()
            .enumerate()
            .skip(self.line_position)
            .map(|(row, line)| {
                let text = self.eligible(session, line).then(|| self.element(line, tl));
                (row, text)
            })
            .collect();

        for (row, maybe_text) in candidates {
            self.line_position = row;
            if let Some(txt) = maybe_text
                && let Some(span) = self.next_in(host, &txt, self.text_position)
                && (!self.only_option || self.keep_finding(&txt, span.position))
            {
                self.select_match(host, document, row, txt, span);
                self.end_find(host, with_window, true, done);
                return;
            }
            self.text_position = 0;
            self.line_position = row + 1;
        }
        self.line_position = 0;
        self.fromstart = true;
        if !self.was_reset_to_start {
            self.was_reset_to_start = true;
            self.seek_from_start(host, document, with_window, done);
            return;
        }
        self.not_found(host);
        self.end_find(host, with_window, false, done);
    }

    fn not_found(&self, host: &mut dyn FindReplaceHost) {
        let phrase = to_u8(&self.find_string);
        let mut msg = b"Could not find the specified phrase \"".to_vec();
        msg.extend_from_slice(&phrase);
        msg.extend_from_slice(b"\".");
        self.tell(
            host,
            FindQuestion {
                kind: FindQuestionKind::Message,
                text: msg,
                argument: phrase,
                title: b"Confirmation".to_vec(),
                info: FindQuestionInfo::NotFound,
                ..FindQuestion::default()
            },
        );
    }

    pub fn find_previous(&mut self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) {
        if !self.begin(Some(window)) {
            return;
        }
        if self.window.scope == FindScope::Folder {
            host.finished();
            return;
        }
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        let w = self.window.clone();
        if host.session(id).is_none() || self.update_values(host, &w) {
            host.finished();
            return;
        }
        self.check_styles(host, id, StylesContinuation::SeekBack { document: id });
    }

    pub fn find_previous_again(&mut self, host: &mut dyn FindReplaceHost) {
        if !self.begin(None) {
            return;
        }
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        if self.find_string.is_empty() || host.session(id).is_none() {
            host.finished();
            return;
        }
        let found = self.seek_back(host, id);
        self.end_find(host, false, found, FindContinuation::Finish);
    }

    fn seek_back(&mut self, host: &mut dyn FindReplaceHost, document: DocumentId) -> bool {
        if host.session(document).is_none() {
            return false;
        }
        let all = self.places(host, document);
        if all.is_empty() {
            self.not_found(host);
            return false;
        }
        let Some(session) = host.session(document) else {
            return false;
        };
        let here = self.current_place(document, session);
        let anchor = here.unwrap_or(Place {
            row: row_of(session, session.selection().active),
            span: Span {
                position: 0,
                length: 0,
            },
        });
        let chosen = all
            .iter()
            .rev()
            .find(|p| {
                p.row < anchor.row
                    || (p.row == anchor.row && p.span.position < anchor.span.position)
            })
            .copied()
            .unwrap_or_else(|| *all.last().unwrap());
        let tl = translation_mode(session);
        let text = match session.document().lines().nth(chosen.row) {
            Some(line) => self.element(line, tl),
            None => return false,
        };
        self.oldfind = self.find_string.clone();
        self.select_match(host, document, chosen.row, text, chosen.span);
        true
    }

    /// Counts matches that `find` walks in the editing target without questions or log lines.
    pub fn count(&self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) -> FindCount {
        let mut out = FindCount::default();
        let Some(id) = host.current_id() else {
            return out;
        };
        if host.session(id).is_none() || window.scope == FindScope::Folder {
            return out;
        }
        let mut probe = FindReplace::new(Arc::clone(&self.engine));
        probe.quiet = true;
        if probe.update_values(host, window) {
            return out;
        }
        if !window.styles.is_empty() {
            let mut wrapped = vec![b',' as u16];
            wrapped.extend_from_slice(&to_u16(&window.styles));
            wrapped.push(b',' as u16);
            probe.styles_as_text = wrapped;
        }
        let all = probe.places(host, id);
        out.total = all.len();
        if let Some(session) = host.session(id) {
            let mut rows = all.iter().map(|place| place.row).peekable();
            let lines = session.document().lines().enumerate();
            out.lines = lines
                .filter(|(row, _)| std::iter::from_fn(|| rows.next_if_eq(row)).count() > 0)
                .map(|(_, line)| line.id)
                .collect();
        }
        if probe.find_string != self.oldfind {
            return out;
        }
        if let Some(session) = host.session(id)
            && let Some(here) = self.current_place(id, session)
            && let Some(at) = all
                .iter()
                .position(|p| p.row == here.row && p.span.position == here.span.position)
        {
            out.current = at + 1;
        }
        out
    }

    /// Returns the regex engine's compile error message for an invalid expression, else empty.
    pub fn pattern_error(
        &self,
        host: &mut dyn FindReplaceHost,
        window: &FindReplaceSettings,
    ) -> String {
        let mut probe = FindReplace::new(Arc::clone(&self.engine));
        probe.quiet = true;
        probe.update_values(host, window);
        u16_to_string(&probe.pattern_error)
    }

    fn end_find(
        &mut self,
        host: &mut dyn FindReplaceHost,
        with_window: bool,
        found: bool,
        done: FindContinuation,
    ) {
        if self.fromstart {
            if with_window {
                let w = self.window.clone();
                self.add_recent(host, &w);
            }
            self.fromstart = false;
        }
        self.finish_find(host, found, done);
    }

    fn finish_find(
        &mut self,
        host: &mut dyn FindReplaceHost,
        _found: bool,
        done: FindContinuation,
    ) {
        match done {
            FindContinuation::Finish => host.finished(),
            FindContinuation::ReplaceInitial => self.replace_second(host, true),
            FindContinuation::ReplaceAfterMissing | FindContinuation::ReplaceFound => {
                self.replace_found(host);
            }
        }
    }

    fn clear_results(&mut self) {
        self.results.clear();
        self.replace_checked_enabled = true;
    }

    #[allow(clippy::too_many_arguments)]
    fn find_in_line(
        &mut self,
        host: &mut dyn FindReplaceHost,
        text: &[u16],
        line_text: &[u16],
        document: Option<DocumentId>,
        is_first: &mut bool,
        line_pos: usize,
        line_pos_id: usize,
        header: &[u8],
        tl: bool,
    ) {
        let lfind = if !self.reg_ex {
            if self.match_case {
                self.find_string.clone()
            } else {
                fold_case_utf16(&self.find_string)
            }
        } else {
            Vec::new()
        };
        let mut logs = Vec::new();
        self.find_in_line_with_logs(
            &mut logs,
            &lfind,
            text,
            line_text,
            document,
            is_first,
            line_pos,
            line_pos_id,
            header,
            tl,
        );
        for log in logs {
            host.log_line(log);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn find_in_line_with_logs(
        &mut self,
        logs: &mut Vec<FindLog>,
        lfind: &[u16],
        text: &[u16],
        line_text: &[u16],
        document: Option<DocumentId>,
        is_first: &mut bool,
        line_pos: usize,
        line_pos_id: usize,
        header: &[u8],
        tl: bool,
    ) {
        let mut tab_text_position = 0_usize;
        let ltext = if !self.reg_ex && !self.match_case {
            Some(fold_case_utf16(text))
        } else {
            None
        };
        let search_text: &[u16] = ltext.as_deref().unwrap_or(text);
        loop {
            let (found_position, found_length) = if !(self.start_line || self.end_line)
                && (self.find_string.is_empty() || text.is_empty())
            {
                if text.is_empty() && self.find_string.is_empty() {
                    (0_usize, 0_usize)
                } else {
                    break;
                }
            } else if self.reg_ex {
                let Some(span) =
                    self.search_with_logs(logs, mid_u16(text, tab_text_position, None))
                else {
                    break;
                };
                (span.position + tab_text_position, span.length)
            } else {
                if self.start_line && (search_text.starts_with(lfind) || lfind.is_empty()) {
                    tab_text_position = 0;
                }
                let pos = if self.end_line {
                    if search_text.ends_with(lfind) || lfind.is_empty() {
                        tab_text_position = 0;
                        Some(text.len() - lfind.len())
                    } else {
                        None
                    }
                } else {
                    find_u16(search_text, lfind, tab_text_position)
                };
                let Some(pos) = pos else {
                    break;
                };
                (pos, lfind.len())
            };

            if self.only_option && !self.keep_finding(text, found_position) {
                break;
            }
            if *is_first {
                self.results.push(FindResult {
                    header: true,
                    text: to_u16(header),
                    ..FindResult::default()
                });
                *is_first = false;
            }
            let mut r = FindResult {
                start: found_position,
                length: found_length,
                document,
                path: if document.is_none() {
                    header.to_vec()
                } else {
                    Vec::new()
                },
                key_line: line_pos,
                id_line: line_pos_id + 1,
                ..FindResult::default()
            };
            if self.field != FindField::Text {
                let mut combined = text.to_vec();
                combined.extend_from_slice(&to_u16(b"  ->  "));
                combined.extend_from_slice(line_text);
                r.text = combined;
            } else if tl && let Some(nl) = text.iter().position(|&c| c == b'\n' as u16) {
                r.translation = nl < found_position;
                if r.translation {
                    r.start = found_position - nl - 1;
                    r.text = text[nl + 1..].to_vec();
                } else {
                    r.text = text[..nl].to_vec();
                }
            } else {
                r.text = text.to_vec();
            }
            self.results.push(r);
            if tab_text_position >= text.len() || self.start_line {
                break;
            }
            if self.end_line && !self.reg_ex {
                break;
            }
            tab_text_position = found_position + 1;
        }
    }

    fn find_all_in_tab(
        &mut self,
        host: &mut dyn FindReplaceHost,
        document: DocumentId,
        all_lines: bool,
        selected_only: bool,
    ) {
        let header = host.tab_name(document).unwrap_or_default();
        let lfind = if !self.reg_ex {
            if self.match_case {
                self.find_string.clone()
            } else {
                fold_case_utf16(&self.find_string)
            }
        } else {
            Vec::new()
        };
        let exact_finder = if !self.reg_ex
            && self.match_case
            && !self.find_string.is_empty()
            && !self.start_line
            && !self.end_line
            && self.window.find.is_ascii()
        {
            Some(memchr::memmem::Finder::new(&self.window.find).into_owned())
        } else {
            None
        };
        let ascii_ci_needle = if !self.reg_ex
            && !self.match_case
            && !self.find_string.is_empty()
            && !self.start_line
            && !self.end_line
            && self.window.find.is_ascii()
        {
            Some(self.window.find.to_ascii_lowercase())
        } else {
            None
        };

        let mut error_logs = Vec::new();
        {
            let Some(session) = host.session(document) else {
                return;
            };
            let tl = translation_mode(session);
            let first = first_selection(session);
            let start_row = if !all_lines { first.unwrap_or(0) } else { 0 };
            let mut position_id = if start_row > 0 {
                shown_row(session, start_row)
            } else {
                0
            };
            let styles = !self.styles_as_text.is_empty();
            let mut is_first = true;

            for (row, line) in session.document().lines().enumerate().skip(start_row) {
                if line.visibility == LineVisibility::Hidden {
                    continue;
                }
                if self.skip_comments && line.comment {
                    position_id += 1;
                    continue;
                }
                let style_match = styles && {
                    let mut needle = vec![b',' as u16];
                    needle.extend_from_slice(&to_u16(&line.style));
                    needle.push(b',' as u16);
                    find_u16(&self.styles_as_text, &needle, 0).is_some()
                };
                let eligible = (!styles && !selected_only)
                    || style_match
                    || (selected_only && session.selection().selected.contains(&line.id));
                let pos_id = position_id;
                position_id += 1;
                if !eligible {
                    continue;
                }

                if let Some(ref finder) = exact_finder
                    && let Some(raw) = self.raw_field_bytes(line, tl)
                {
                    let Some(mut found_pos) = finder.find(raw) else {
                        continue;
                    };
                    if !self.only_option && !tl && self.field == FindField::Text && raw.is_ascii() {
                        let text_u16 = to_u16(raw);
                        if is_first {
                            self.results.push(FindResult {
                                header: true,
                                text: to_u16(&header),
                                ..FindResult::default()
                            });
                            is_first = false;
                        }
                        let needle_len = finder.needle().len();
                        loop {
                            let next_from = found_pos + 1;
                            let next_match = if next_from < raw.len() {
                                finder.find(&raw[next_from..]).map(|rel| next_from + rel)
                            } else {
                                None
                            };
                            if let Some(next) = next_match {
                                self.results.push(FindResult {
                                    start: found_pos,
                                    length: needle_len,
                                    document: Some(document),
                                    key_line: row,
                                    id_line: pos_id + 1,
                                    text: text_u16.clone(),
                                    ..FindResult::default()
                                });
                                found_pos = next;
                            } else {
                                self.results.push(FindResult {
                                    start: found_pos,
                                    length: needle_len,
                                    document: Some(document),
                                    key_line: row,
                                    id_line: pos_id + 1,
                                    text: text_u16,
                                    ..FindResult::default()
                                });
                                break;
                            }
                        }
                        continue;
                    }
                } else if let Some(ref needle) = ascii_ci_needle
                    && let Some(raw) = self.raw_field_bytes(line, tl)
                    && raw.is_ascii()
                {
                    let Some(mut found_pos) = find_bytes_ascii_ci(raw, needle, 0) else {
                        continue;
                    };
                    if !self.only_option && !tl && self.field == FindField::Text {
                        let text_u16 = to_u16(raw);
                        if is_first {
                            self.results.push(FindResult {
                                header: true,
                                text: to_u16(&header),
                                ..FindResult::default()
                            });
                            is_first = false;
                        }
                        loop {
                            let next_from = found_pos + 1;
                            let next_match = if next_from < raw.len() {
                                find_bytes_ascii_ci(raw, needle, next_from)
                            } else {
                                None
                            };
                            if let Some(next) = next_match {
                                self.results.push(FindResult {
                                    start: found_pos,
                                    length: needle.len(),
                                    document: Some(document),
                                    key_line: row,
                                    id_line: pos_id + 1,
                                    text: text_u16.clone(),
                                    ..FindResult::default()
                                });
                                found_pos = next;
                            } else {
                                self.results.push(FindResult {
                                    start: found_pos,
                                    length: needle.len(),
                                    document: Some(document),
                                    key_line: row,
                                    id_line: pos_id + 1,
                                    text: text_u16,
                                    ..FindResult::default()
                                });
                                break;
                            }
                        }
                        continue;
                    }
                } else if self.reg_ex
                    && !self.find_string.is_empty()
                    && let Some(raw) = self.raw_field_bytes(line, tl)
                    && !raw.is_empty()
                    && let Ok(s) = std::str::from_utf8(raw)
                    && let Some(re) = self.regex.as_ref()
                {
                    match re.find_at(s, 0) {
                        Ok(None) => continue,
                        Err(err) => {
                            if !self.quiet {
                                let msg = err.to_string().into_bytes();
                                let mut full =
                                    b"Failed to find match for regular expression: ".to_vec();
                                full.extend_from_slice(&msg);
                                error_logs.push(FindLog {
                                    kind: FindLogKind::MatchError,
                                    text: full,
                                    first: msg,
                                    second: Vec::new(),
                                });
                            }
                            continue;
                        }
                        Ok(Some(first_match))
                            if !self.only_option && !tl && self.field == FindField::Text =>
                        {
                            let text_u16: Vec<u16> = s.encode_utf16().collect();
                            if is_first {
                                self.results.push(FindResult {
                                    header: true,
                                    text: to_u16(&header),
                                    ..FindResult::default()
                                });
                                is_first = false;
                            }
                            let mut byte_start = first_match.range.start;
                            let mut byte_end = first_match.range.end;
                            loop {
                                let start_u16 = utf8_to_utf16_units(s, byte_start);
                                let end_u16 = utf8_to_utf16_units(s, byte_end);
                                let next_hit = if self.start_line {
                                    None
                                } else {
                                    let step =
                                        s[byte_start..].chars().next().map_or(1, char::len_utf8);
                                    let next_byte = byte_start + step;
                                    if next_byte >= s.len() {
                                        None
                                    } else {
                                        match re.find_at(&s[next_byte..], 0) {
                                            Ok(Some(m)) => Some((
                                                m.range.start + next_byte,
                                                m.range.end + next_byte,
                                            )),
                                            Ok(None) => None,
                                            Err(err) => {
                                                if !self.quiet {
                                                    let msg = err.to_string().into_bytes();
                                                    let mut full =
                                                        b"Failed to find match for regular expression: "
                                                            .to_vec();
                                                    full.extend_from_slice(&msg);
                                                    error_logs.push(FindLog {
                                                        kind: FindLogKind::MatchError,
                                                        text: full,
                                                        first: msg,
                                                        second: Vec::new(),
                                                    });
                                                }
                                                None
                                            }
                                        }
                                    }
                                };
                                if let Some((ns, ne)) = next_hit {
                                    self.results.push(FindResult {
                                        start: start_u16,
                                        length: end_u16.saturating_sub(start_u16),
                                        document: Some(document),
                                        key_line: row,
                                        id_line: pos_id + 1,
                                        text: text_u16.clone(),
                                        ..FindResult::default()
                                    });
                                    byte_start = ns;
                                    byte_end = ne;
                                } else {
                                    self.results.push(FindResult {
                                        start: start_u16,
                                        length: end_u16.saturating_sub(start_u16),
                                        document: Some(document),
                                        key_line: row,
                                        id_line: pos_id + 1,
                                        text: text_u16,
                                        ..FindResult::default()
                                    });
                                    break;
                                }
                            }
                            continue;
                        }
                        Ok(Some(_)) => {}
                    }
                }

                let elem = self.element(line, tl);
                let shown = if self.field != FindField::Text {
                    if line.translation().is_empty() {
                        to_u16(&line.text)
                    } else {
                        to_u16(line.translation())
                    }
                } else {
                    Vec::new()
                };
                self.find_in_line_with_logs(
                    &mut error_logs,
                    &lfind,
                    &elem,
                    &shown,
                    Some(document),
                    &mut is_first,
                    row,
                    pos_id,
                    &header,
                    tl,
                );
            }
        }
        for log in error_logs {
            host.log_line(log);
        }
    }

    pub fn find_all_in_current(
        &mut self,
        host: &mut dyn FindReplaceHost,
        window: &FindReplaceSettings,
    ) {
        if !self.begin(Some(window)) {
            return;
        }
        self.clear_results();
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        if host.session(id).is_none() {
            host.finished();
            return;
        }
        self.check_styles(
            host,
            id,
            StylesContinuation::FindAllInCurrent { document: id },
        );
    }

    pub fn find_in_all_opened(
        &mut self,
        host: &mut dyn FindReplaceHost,
        window: &FindReplaceSettings,
    ) {
        if !self.begin(Some(window)) {
            return;
        }
        self.clear_results();
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        if host.session(id).is_none() {
            host.finished();
            return;
        }
        self.check_styles(host, id, StylesContinuation::FindInAllOpened);
    }

    fn replace_in_line(&self, host: &mut dyn FindReplaceHost, text: &mut Vec<u16>) -> usize {
        if !(self.start_line || self.end_line) && (self.find_string.is_empty() || text.is_empty()) {
            if text.is_empty() && self.find_string.is_empty() {
                *text = self.replace_string.clone();
                return 1;
            }
            return 0;
        }
        if self.start_line || self.end_line {
            // MUST KILL: compared literally even with a regular expression ("^x", "x$")
            let ltext = if self.match_case {
                text.clone()
            } else {
                fold_case_utf16(text)
            };
            let lfind = if self.match_case {
                self.find_string.clone()
            } else {
                fold_case_utf16(&self.find_string)
            };
            let starts_tag_block = ltext.starts_with(&[b'{' as u16]);
            let ends_tag_block = ltext.ends_with(&[b'}' as u16]);
            if self.start_line
                && (!self.only_option
                    || (!starts_tag_block && self.only_text)
                    || (starts_tag_block && !self.only_text))
            {
                if ltext.starts_with(&lfind) || lfind.is_empty() {
                    replace_range_u16(text, 0, lfind.len(), &self.replace_string);
                    return 1;
                }
                return 0;
            }
            if self.end_line
                && (!self.only_option
                    || (!ends_tag_block && self.only_text)
                    || (ends_tag_block && !self.only_text))
            {
                if ltext.ends_with(&lfind) || lfind.is_empty() {
                    let len = text.len();
                    replace_range_u16(text, len - lfind.len(), len, &self.replace_string);
                    return 1;
                }
                return 0;
            }
            return 0;
        }

        let mut linereps = 0_usize;
        let lfind = if self.match_case {
            self.find_string.clone()
        } else {
            fold_case_utf16(&self.find_string)
        };
        let ltext = if self.match_case {
            text.clone()
        } else {
            fold_case_utf16(text)
        };
        let mut newpos = 0_usize;
        let mut flen = lfind.len();
        let mut reps_diff = 0_isize;
        loop {
            let text_pos = if self.reg_ex {
                let Some(span) = self.search(host, mid_u16(&ltext, newpos, None)) else {
                    break;
                };
                flen = span.length;
                span.position + newpos
            } else {
                let Some(pos) = find_u16(&ltext, &lfind, newpos) else {
                    break;
                };
                pos
            };
            // MUST KILL: advances by the pattern's length, also for a regular expression
            newpos = text_pos + lfind.len();
            let at = text_pos as isize + reps_diff;
            if at < 0 || (at as usize) >= text.len() {
                break;
            }
            let at = at as usize;
            if !self.only_option || self.keep_finding(text, at) {
                if self.reg_ex {
                    let mut matched = mid_u16(text, at, Some(flen)).to_vec();
                    self.regex_replace(host, &mut matched, &self.replace_string, 0);
                    let new_len = matched.len();
                    replace_range_u16(text, at, flen, &matched);
                    reps_diff += new_len as isize - flen as isize;
                } else {
                    replace_range_u16(text, at, flen, &self.replace_string);
                    reps_diff += self.replace_string.len() as isize - flen as isize;
                }
                linereps += 1;
            }
        }
        linereps
    }

    fn replace_all_in_tab(
        &self,
        host: &mut dyn FindReplaceHost,
        document: DocumentId,
        all_lines: bool,
        selected_only: bool,
    ) -> usize {
        let not_styles = self.styles_as_text.is_empty();
        let compute = |host: &mut dyn FindReplaceHost| -> (Vec<(LineId, Vec<u16>)>, usize, bool) {
            let Some(session) = host.session(document) else {
                return (Vec::new(), 0, false);
            };
            let tl = translation_mode(session);
            let first = first_selection(session);
            let start_row = if !all_lines { first.unwrap_or(0) } else { 0 };
            let targets: Vec<(LineId, Vec<u16>)> = session
                .document()
                .lines()
                .skip(start_row)
                .filter(|line| {
                    if !host.action_line_visible(document, line.id)
                        || (self.skip_comments && line.comment)
                    {
                        return false;
                    }
                    let style_ok = not_styles || {
                        let mut needle = vec![b',' as u16];
                        needle.extend_from_slice(&to_u16(&line.style));
                        needle.push(b',' as u16);
                        find_u16(&self.styles_as_text, &needle, 0).is_some()
                    };
                    style_ok && !(selected_only && !session.selection().selected.contains(&line.id))
                })
                .map(|line| (line.id, self.element(line, tl)))
                .collect();
            let mut changes = Vec::new();
            let mut total = 0;
            for (id, mut txt) in targets {
                let reps = self.replace_in_line(host, &mut txt);
                if reps > 0 {
                    changes.push((id, txt));
                    let locked = host.session(document).and_then(|s| s.edit_lock(id));
                    total += if locked.is_some() { 0 } else { reps };
                }
            }
            (changes, total, tl)
        };

        let (mut changes, mut total, mut tl) = compute(host);
        if changes.is_empty() {
            return 0;
        }
        let overlaps_draft = host
            .session(document)
            .and_then(DocumentSession::draft_line)
            .is_some_and(|draft| changes.iter().any(|(id, _)| *id == draft));
        if overlaps_draft {
            if let Some(session) = host.session_mut(document) {
                session.commit_draft();
            }
            (changes, total, tl) = compute(host);
            if changes.is_empty() {
                return 0;
            }
        }
        let touches: BTreeSet<LineId> = changes.iter().map(|(id, _)| *id).collect();
        let field = self.field;
        let ran = if let Some(session) = host.session_mut(document) {
            let version = session.next_change_version();
            let command = Command::new(
                b"Replace all".to_vec(),
                session.revision(),
                touches,
                false,
                move |doc| {
                    for (id, value) in &changes {
                        let Some(existing) = doc.line(*id) else {
                            return false;
                        };
                        let mut updated = (**existing).clone();
                        set_element(&mut updated, field, value, tl);
                        updated.edited = true;
                        updated.change_version = version;
                        if !doc.replace_line(SharedLine::new(updated)) {
                            return false;
                        }
                    }
                    true
                },
            );
            session.run_on_unlocked(command).is_ok()
        } else {
            false
        };
        if !ran {
            return 0;
        }
        host.changed(document);
        total
    }

    fn match_still_there(&self, host: &dyn FindReplaceHost) -> bool {
        if !self.match_valid {
            return false;
        }
        let (Some(start), Some(end)) = (self.findstart, self.findend) else {
            return false;
        };
        if end < start {
            return false;
        }
        let Some(doc_id) = host.current_id() else {
            return false;
        };
        if Some(doc_id) != self.match_document {
            return false;
        }
        let Some(session) = host.session(doc_id) else {
            return false;
        };
        let Some(line) = session.document().lines().nth(self.reprow) else {
            return false;
        };
        Some(line.id) == self.match_line
            && self.element(line, translation_mode(session)) == self.match_text
    }

    pub fn replace(&mut self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) {
        if !self.begin(Some(window)) {
            return;
        }
        if !window.replace_shown {
            host.log_line(FindLog {
                kind: FindLogKind::ReplaceHidden,
                text: b"Replace called while the replace row is hidden".to_vec(),
                first: Vec::new(),
                second: Vec::new(),
            });
            host.finished();
            return;
        }
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        let Some(session) = host.session(id) else {
            host.finished();
            return;
        };
        let active_row = row_of(session, session.selection().active);
        if self.last_active != active_row {
            self.run_find(host, true, FindContinuation::ReplaceInitial);
            return;
        }
        self.replace_second(host, false);
    }

    fn replace_second(&mut self, host: &mut dyn FindReplaceHost, searched: bool) {
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        if host.session(id).is_none() {
            host.finished();
            return;
        }
        let find1 = to_u16(&self.window.find);
        if find1 != self.oldfind || self.findstart.is_none() || self.findend.is_none() {
            self.fromstart = true;
            self.oldfind = find1;
            self.run_find(host, true, FindContinuation::ReplaceFound);
            return;
        }
        if !self.match_still_there(host) && !searched {
            self.run_find(host, true, FindContinuation::ReplaceAfterMissing);
            return;
        }
        self.replace_found(host);
    }

    fn replace_found(&mut self, host: &mut dyn FindReplaceHost) {
        let Some(doc_id) = host.current_id() else {
            host.finished();
            return;
        };
        let (Some(start), Some(end)) = (self.findstart, self.findend) else {
            host.finished();
            return;
        };
        if !self.match_still_there(host) {
            host.finished();
            return;
        }
        let wrep = self.window.field;
        let rep = to_u16(&self.window.replace);
        let Some(line_id) = host
            .session(doc_id)
            .and_then(|s| s.document().lines().nth(self.reprow).map(|l| l.id))
        else {
            host.finished();
            return;
        };
        if let Some(session) = host.session_mut(doc_id)
            && session.draft_line() == Some(line_id)
        {
            session.commit_draft();
        }
        let (mut replaced_text, tl) = {
            let Some(session) = host.session(doc_id) else {
                host.finished();
                return;
            };
            let Some(line) = session.document().lines().nth(self.reprow) else {
                host.finished();
                return;
            };
            let tl = translation_mode(session);
            let searched = self.field;
            self.field = wrep;
            let text = self.element(line, tl);
            self.field = searched;
            (text, tl)
        };
        let length = end.saturating_sub(start);
        if start > replaced_text.len() {
            host.finished();
            return;
        }
        if self.window.regex && self.regex.is_some() {
            let mut place = mid_u16(&replaced_text, start, Some(length)).to_vec();
            let reps = self.regex_replace(host, &mut place, &rep, 1);
            if reps > 0 {
                replace_range_u16(&mut replaced_text, start, length, &place);
            } else {
                replace_range_u16(&mut replaced_text, start, length, &rep);
            }
        } else {
            replace_range_u16(&mut replaced_text, start, length, &rep);
        }
        let ran = if let Some(session) = host.session_mut(doc_id) {
            let version = session.next_change_version();
            let mut touches = BTreeSet::new();
            touches.insert(line_id);
            let command = Command::new(
                b"Replace".to_vec(),
                session.revision(),
                touches,
                false,
                move |doc| {
                    let Some(existing) = doc.line(line_id) else {
                        return false;
                    };
                    let mut updated = (**existing).clone();
                    set_element(&mut updated, wrep, &replaced_text, tl);
                    updated.edited = true;
                    updated.change_version = version;
                    doc.replace_line(SharedLine::new(updated))
                },
            );
            session.run(command).is_ok()
        } else {
            false
        };
        if ran {
            host.changed(doc_id);
        }
        self.match_valid = false;
        self.text_position = start + rep.len();
        self.run_find(host, true, FindContinuation::Finish);
    }

    pub fn replace_all(&mut self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) {
        if !self.begin(Some(window)) {
            return;
        }
        if !window.replace_shown {
            host.finished();
            return;
        }
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        let w = self.window.clone();
        if host.session(id).is_none() || self.update_values(host, &w) {
            host.finished();
            return;
        }
        self.check_styles(host, id, StylesContinuation::ReplaceAll { document: id });
    }

    pub fn replace_in_all_opened(
        &mut self,
        host: &mut dyn FindReplaceHost,
        window: &FindReplaceSettings,
    ) {
        if !self.begin(Some(window)) {
            return;
        }
        if !window.replace_shown {
            host.finished();
            return;
        }
        let Some(id) = host.current_id() else {
            host.finished();
            return;
        };
        if host.session(id).is_none() {
            host.finished();
            return;
        }
        self.check_styles(host, id, StylesContinuation::ReplaceInAllOpened);
    }

    pub fn find_in_files(&mut self, host: &mut dyn FindReplaceHost, window: &FindReplaceSettings) {
        if !self.begin(Some(window)) {
            return;
        }
        self.find_replace_in_files(host, true);
        host.finished();
    }

    pub fn replace_in_files(
        &mut self,
        host: &mut dyn FindReplaceHost,
        window: &FindReplaceSettings,
    ) {
        if !self.begin(Some(window)) {
            return;
        }
        if !window.replace_shown {
            host.finished();
            return;
        }
        let question = FindQuestion {
            kind: FindQuestionKind::ConfirmFiles,
            text: b"Are you sure you want to make changes in all subtitle files?\nIf you make a mistake, backups are in the 'ReplaceBackup' folder.".to_vec(),
            argument: Vec::new(),
            title: b"Info".to_vec(),
            info: FindQuestionInfo::None,
            document: Vec::new(),
            missing: Vec::new(),
            folder: self.window.folder.clone(),
        };
        self.pending = Some(PendingWait::ConfirmFiles);
        if let Some(ans) = host.ask(question, true) {
            self.answer(host, ans);
        }
    }

    fn find_replace_in_files(&mut self, host: &mut dyn FindReplaceHost, find: bool) {
        let window = self.window.clone();
        let filters = if window.field != FindField::Text {
            b"*.ass;*.hss".to_vec()
        } else if window.filters.is_empty() {
            b"*.ass;*.hss;*.srt;*.sub;*.txt;*.mpl2".to_vec()
        } else {
            window.filters.clone()
        };
        let mut paths = Vec::new();
        for token in filter_tokens(&filters) {
            let Some(found) = host.list_files(
                &window.folder,
                &token,
                window.subfolders,
                window.hidden_folders,
            ) else {
                self.tell(
                    host,
                    FindQuestion {
                        kind: FindQuestionKind::Message,
                        text: b"Search path is invalid".to_vec(),
                        info: FindQuestionInfo::InvalidPath,
                        folder: window.folder.clone(),
                        ..FindQuestion::default()
                    },
                );
                break;
            };
            paths.extend(found);
        }
        paths.retain(|p| {
            matches!(
                extension_lower(p).as_str(),
                "ass" | NATIVE | "srt" | "sub" | "txt" | "mpl2"
            )
        });
        if paths.is_empty() {
            return;
        }
        if self.update_values(host, &window) {
            return;
        }
        if find {
            self.results_in_files = true;
            self.clear_results();
        }
        let mut replacements = 0_usize;
        for path in &paths {
            replacements += self.find_replace_in_file(host, path, find);
        }
        if !find && replacements > 0 {
            let num = replacements.to_string().into_bytes();
            let mut msg = b"Replaced ".to_vec();
            msg.extend_from_slice(&num);
            msg.extend_from_slice(b" times.");
            self.tell(
                host,
                FindQuestion {
                    kind: FindQuestionKind::Message,
                    text: msg,
                    argument: num,
                    title: b"Find and Replace".to_vec(),
                    info: FindQuestionInfo::Replaced,
                    ..FindQuestion::default()
                },
            );
            self.add_recent(host, &window);
        } else if find {
            self.results_shown = true;
        }
        self.add_recent(host, &window);
    }

    fn find_replace_in_file(
        &mut self,
        host: &mut dyn FindReplaceHost,
        path: &[u8],
        find: bool,
    ) -> usize {
        let kind = FileKind::of(path);
        if kind == FileKind::Native {
            return if find {
                self.find_in_native(host, path);
                0
            } else {
                self.replace_in_native(host, path)
            };
        }
        let Some(mut subs_text) = host.read_file(path) else {
            if !find {
                safe_to_rewrite(host, path);
            }
            return 0;
        };
        let mut replaced_text = Vec::new();
        let mut tab_line_position = 0_usize;
        let mut position_id = 0_usize;
        let is_srt = kind == FileKind::Srt;
        let is_ass = kind == FileKind::Ass;
        let mut tl_mode_style = Vec::new();
        let mut has_tl_mode = false;
        let crlf = [b'\r' as u16, b'\n' as u16];
        if is_ass {
            let tl_key = to_u16(b"TLMode Style:");
            if let Some(tl) = find_u16(&subs_text, &tl_key, 0) {
                has_tl_mode = true;
                if let Some(nl) = subs_text[tl + 13..].iter().position(|&c| c == b'\n' as u16) {
                    tl_mode_style = trim_both_u16(&subs_text[tl + 13..tl + 13 + nl]);
                }
            }
            let Some(events) = ass_events_start(&subs_text) else {
                return 0;
            };
            if !find {
                replaced_text = crlf_u16(&subs_text[..events]);
            }
            subs_text = subs_text[events..].to_vec();
        }
        let mut is_first = true;
        let mut file_replacements = 0_usize;
        let column = column_of(self.field);
        for piece in file_pieces(&subs_text, kind) {
            if piece.blank {
                if !find {
                    replaced_text.extend_from_slice(&piece.line_end);
                }
                continue;
            }
            let dial = raw_dialogue_fields(&to_u8(&piece.token));
            let searched = piece.searched_text(&dial, self.field, kind);
            let mut dialtxt = searched.clone();
            let style_u16 = to_u16(&dial.style);
            if dial.comment && self.skip_comments {
                let not_tl_style = style_u16 != tl_mode_style;
                if !is_ass || !has_tl_mode || not_tl_style {
                    tab_line_position += 1;
                    position_id += 1;
                }
                if not_tl_style {
                    if !find {
                        replaced_text.extend_from_slice(if is_srt {
                            &piece.token
                        } else {
                            &piece.raw
                        });
                        replaced_text.extend_from_slice(&piece.line_end);
                    }
                    continue;
                }
            }
            if find {
                let dial_text_u16 = if kind == FileKind::KeepsItsBytes {
                    searched
                } else {
                    to_u16(&dial.text)
                };
                self.find_in_line(
                    host,
                    &dialtxt,
                    &dial_text_u16,
                    None,
                    &mut is_first,
                    tab_line_position,
                    position_id,
                    path,
                    false,
                );
            } else {
                let reps = self.replace_in_line(host, &mut dialtxt);
                if is_srt {
                    replaced_text
                        .extend_from_slice(&to_u16((tab_line_position + 1).to_string().as_bytes()));
                    replaced_text.extend_from_slice(&crlf);
                }
                if reps > 0 {
                    replaced_text.extend_from_slice(&changed_piece(
                        &piece, kind, column, &searched, &dialtxt,
                    ));
                    file_replacements += reps;
                } else {
                    replaced_text.extend_from_slice(if is_srt { &piece.token } else { &piece.raw });
                    replaced_text.extend_from_slice(&piece.line_end);
                    if is_srt {
                        replaced_text.extend_from_slice(&crlf);
                    }
                }
            }
            if !is_ass || !has_tl_mode || style_u16 != tl_mode_style {
                tab_line_position += 1;
                position_id += 1;
            }
        }
        if file_replacements > 0 {
            let saved = safe_to_rewrite(host, path)
                && backed_up(host, path)
                && written(host, path, &replaced_text);
            if !saved {
                return 0;
            }
        }
        file_replacements
    }

    /// Included Lines are left to the search of their own file.
    fn find_in_native(&mut self, host: &mut dyn FindReplaceHost, path: &[u8]) {
        let Some(session) = host.read_native(path) else {
            return;
        };
        let tl = translation_mode(&session);
        let mut is_first = true;
        for (row, line) in session.document().lines().enumerate() {
            let included = session.line_lock(line.id) == Some(LockReason::Included);
            if included || (self.skip_comments && line.comment) {
                continue;
            }
            let text = self.element(line, tl);
            let shown = to_u16(&line.text);
            self.find_in_line(host, &text, &shown, None, &mut is_first, row, row, path, tl);
        }
    }

    fn replace_in_native(&self, host: &mut dyn FindReplaceHost, path: &[u8]) -> usize {
        let Some(session) = host.read_native(path) else {
            return 0;
        };
        let tl = translation_mode(&session);
        let mut edit = NativeEdit::default();
        for (row, line) in session.document().lines().enumerate() {
            let lock = session.edit_lock(line.id);
            if lock == Some(LockReason::Included) || (self.skip_comments && line.comment) {
                continue;
            }
            let mut text = self.element(line, tl);
            let count = self.replace_in_line(host, &mut text);
            if count == 0 {
                continue;
            }
            if lock.is_some() {
                edit.locked.push(row + 1);
                continue;
            }
            let mut updated = Line::clone(line);
            set_element(&mut updated, self.field, &text, tl);
            edit.lines.push(updated);
            edit.count += count;
        }
        edit.write(host, path, session)
    }

    fn replace_checked_in_native(
        &self,
        host: &mut dyn FindReplaceHost,
        path: &[u8],
        results: &[FindResult],
    ) -> usize {
        let Some(session) = host.read_native(path) else {
            return 0;
        };
        let mut edit = NativeEdit::default();
        let mut found = results.chunk_by(|a, b| a.key_line == b.key_line).peekable();
        for (row, line) in session.document().lines().enumerate() {
            let Some(found) = found.next_if(|found| found[0].key_line == row) else {
                if found.peek().is_none() {
                    break;
                }
                continue;
            };
            if session.edit_lock(line.id).is_some() {
                edit.locked.push(found[0].id_line);
                continue;
            }
            let mut updated = Line::clone(line);
            let mut count = 0;
            for part in found.chunk_by(|a, b| a.translation == b.translation) {
                let field = if part[0].translation {
                    updated.translation()
                } else {
                    updated.text.as_slice()
                };
                let mut text = to_u16(field);
                if text != part[0].text {
                    let id = part[0].id_line.to_string();
                    host.log_line(FindLog {
                        kind: FindLogKind::LineEdited,
                        text: format!("Line {id} cannot be replaced,\nbecause it was edited.")
                            .into_bytes(),
                        first: id.into_bytes(),
                        second: Vec::new(),
                    });
                    continue;
                }
                let mut diff = 0;
                for r in part {
                    count +=
                        self.replace_checked_line(host, &mut text, r.start, r.length, &mut diff);
                }
                if part[0].translation {
                    updated.set_translation(to_u8(&text));
                } else {
                    updated.text = to_u8(&text);
                }
            }
            if count > 0 {
                edit.lines.push(updated);
                edit.count += count;
            }
        }
        edit.write(host, path, session)
    }

    pub fn check_all(&mut self, check: bool) {
        for r in &mut self.results {
            r.checked = check;
        }
    }

    pub fn toggle_checked(&mut self, row: usize) {
        if row >= self.results.len() {
            return;
        }
        let next = !self.results[row].checked;
        self.results[row].checked = next;
        if self.results[row].header {
            for r in self.results.iter_mut().skip(row + 1) {
                if r.header {
                    break;
                }
                r.checked = next;
            }
            return;
        }
        let mut header = row;
        while header > 0 && !self.results[header].header {
            header -= 1;
        }
        let something_checked = self.results[header + 1..]
            .iter()
            .take_while(|r| !r.header)
            .any(|r| r.checked);
        if self.results[header].header {
            self.results[header].checked = something_checked;
        }
    }

    pub fn toggle_group(&mut self, header: usize) {
        if header >= self.results.len() || !self.results[header].header {
            return;
        }
        let next = !self.results[header].visible;
        for r in self.results.iter_mut().skip(header + 1) {
            if r.header {
                break;
            }
            r.visible = next;
        }
        self.results[header].visible = next;
    }

    pub fn show_result(&mut self, host: &mut dyn FindReplaceHost, row: usize) {
        if self.busy() || row >= self.results.len() || self.results[row].header {
            return;
        }
        let r = self.results[row].clone();
        if let Some(doc_id) = r.document {
            if host.session(doc_id).is_some() {
                self.show_result_in(host, doc_id, &r);
            }
            return;
        }
        if !host.file_exists(&r.path) {
            return;
        }
        let path = r.path.clone();
        self.pending = Some(PendingWait::OpenFile { result: r });
        if let Some(opened) = host.open_file(&path) {
            self.complete_open_file(host, opened);
        }
    }

    fn show_result_in(&self, host: &mut dyn FindReplaceHost, document: DocumentId, r: &FindResult) {
        let Some(session) = host.session(document) else {
            return;
        };
        let Some(line) = session.document().lines().nth(r.key_line) else {
            return;
        };
        let tl = translation_mode(session);
        let role = if !r.text.is_empty() {
            if tl && r.text == to_u16(&line.text) {
                0
            } else {
                1
            }
        } else if tl && line.translation().is_empty() {
            0
        } else {
            1
        };
        host.show_line(document, line.id, false, role, r.start, r.start + r.length);
    }

    fn replace_checked_line(
        &self,
        host: &mut dyn FindReplaceHost,
        line: &mut Vec<u16>,
        position: usize,
        length: usize,
        diff: &mut isize,
    ) -> usize {
        let at = position as isize - *diff;
        if at < 0 || (at as usize) > line.len() {
            return 0;
        }
        let from = at as usize;
        if self.reg_ex {
            let mut found_string = mid_u16(line, from, Some(length)).to_vec();
            let reps = self.regex_replace(host, &mut found_string, &self.replace_string, 0);
            if reps > 0 {
                let new_len = found_string.len();
                replace_range_u16(line, from, length, &found_string);
                *diff += length as isize - new_len as isize;
            }
            reps
        } else {
            replace_range_u16(line, from, length, &self.replace_string);
            *diff += length as isize - self.replace_string.len() as isize;
            1
        }
    }

    fn replace_checked_in_file(
        &self,
        host: &mut dyn FindReplaceHost,
        results: &[FindResult],
    ) -> usize {
        if results.is_empty() {
            return 0;
        }
        let path = results[0].path.clone();
        let kind = FileKind::of(&path);
        if kind == FileKind::Native {
            return self.replace_checked_in_native(host, &path, results);
        }
        let Some(mut subs_text) = host.read_file(&path) else {
            safe_to_rewrite(host, &path);
            return 0;
        };
        let mut replaced_text = Vec::new();
        let is_srt = kind == FileKind::Srt;
        if kind == FileKind::Ass {
            let Some(events) = ass_events_start(&subs_text) else {
                return 0;
            };
            replaced_text = crlf_u16(&subs_text[..events]);
            subs_text = subs_text[events..].to_vec();
        }
        let crlf = [b'\r' as u16, b'\n' as u16];
        let mut num_of_result = 0_usize;
        let mut num_of_changes = 0_usize;
        let mut line_num = 0_usize;
        let column = column_of(self.field);
        for piece in file_pieces(&subs_text, kind) {
            if piece.blank {
                replaced_text.extend_from_slice(&piece.line_end);
                continue;
            }
            if num_of_result >= results.len() || results[num_of_result].key_line != line_num {
                if is_srt {
                    replaced_text.extend_from_slice(&to_u16((line_num + 1).to_string().as_bytes()));
                    replaced_text.extend_from_slice(&crlf);
                }
                replaced_text.extend_from_slice(if is_srt { &piece.token } else { &piece.raw });
                replaced_text.extend_from_slice(&piece.line_end);
                if is_srt {
                    replaced_text.extend_from_slice(&crlf);
                }
                line_num += 1;
                continue;
            }
            let dial = raw_dialogue_fields(&to_u8(&piece.token));
            let searched = piece.searched_text(&dial, self.field, kind);
            let mut dialtxt = searched.clone();
            let mut replacement_diff = 0_isize;
            let seek = &results[num_of_result];
            if dialtxt != seek.text {
                let id_str = seek.id_line.to_string().into_bytes();
                let mut msg = b"Line ".to_vec();
                msg.extend_from_slice(&id_str);
                msg.extend_from_slice(b" cannot be replaced,\nbecause it was edited.");
                host.log_line(FindLog {
                    kind: FindLogKind::LineEdited,
                    text: msg,
                    first: id_str,
                    second: Vec::new(),
                });
                if is_srt {
                    replaced_text.extend_from_slice(&to_u16((line_num + 1).to_string().as_bytes()));
                    replaced_text.extend_from_slice(&crlf);
                }
                replaced_text.extend_from_slice(if is_srt { &piece.token } else { &piece.raw });
                replaced_text.extend_from_slice(&piece.line_end);
                if is_srt {
                    replaced_text.extend_from_slice(&crlf);
                }
                while num_of_result < results.len() && results[num_of_result].key_line == line_num {
                    num_of_result += 1;
                }
                line_num += 1;
                continue;
            }
            while num_of_result < results.len() && results[num_of_result].key_line == line_num {
                let cur = &results[num_of_result];
                num_of_changes += self.replace_checked_line(
                    host,
                    &mut dialtxt,
                    cur.start,
                    cur.length,
                    &mut replacement_diff,
                );
                num_of_result += 1;
            }
            if is_srt {
                replaced_text.extend_from_slice(&to_u16((line_num + 1).to_string().as_bytes()));
                replaced_text.extend_from_slice(&crlf);
            }
            replaced_text
                .extend_from_slice(&changed_piece(&piece, kind, column, &searched, &dialtxt));
            line_num += 1;
        }
        if num_of_changes == 0 {
            return 0;
        }
        if safe_to_rewrite(host, &path)
            && backed_up(host, &path)
            && written(host, &path, &replaced_text)
        {
            num_of_changes
        } else {
            0
        }
    }

    pub fn replace_checked(&mut self, host: &mut dyn FindReplaceHost, replacement: &[u8]) {
        if !self.begin(None) {
            return;
        }
        if !self.results_shown {
            host.finished();
            return;
        }
        self.replace_checked_enabled = false;
        self.replace_string = to_u16(replacement);
        self.reg_ex = self.results_reg_ex;
        self.match_case = self.results_match_case;
        self.find_string = self.results_find_string.clone();
        if self.reg_ex {
            let pat = self.find_string.clone();
            if !self.compile(host, &pat) {
                host.finished();
                return;
            }
            if self.results_need_prefix {
                let mut prefixed = to_u16(b"\\1");
                prefixed.extend_from_slice(&self.replace_string);
                self.replace_string = prefixed;
            }
        }
        let snapshot = self.results.clone();
        if self.results_in_files {
            let mut group = Vec::new();
            let mut old_path = Vec::new();
            for r in snapshot {
                if r.header || !r.checked {
                    continue;
                }
                if old_path != r.path {
                    self.replace_checked_in_file(host, &group);
                    group.clear();
                }
                old_path = r.path.clone();
                group.push(r);
            }
            self.replace_checked_in_file(host, &group);
            host.finished();
            return;
        }

        struct PendingDoc {
            id: DocumentId,
            changes: usize,
            lines: BTreeMap<LineId, (Vec<u16>, Vec<u16>)>,
            changed: BTreeSet<LineId>,
        }
        let mut pending: Vec<PendingDoc> = Vec::new();
        let tab_ids: BTreeSet<DocumentId> = host.tab_ids().into_iter().collect();
        let mut old_tab: Option<DocumentId> = None;
        let mut old_key_line: Option<usize> = None;
        let mut last_is_text_tl = false;
        let mut skip_line = false;
        let mut replacement_diff = 0_isize;

        for r in snapshot {
            if r.header || !r.checked {
                continue;
            }
            let Some(doc_id) = r.document else {
                continue;
            };
            if !tab_ids.contains(&doc_id) || host.is_protected(doc_id) {
                continue;
            }
            let Some((line_id, orig_text, orig_tl)) = host.session(doc_id).and_then(|s| {
                s.document()
                    .lines()
                    .nth(r.key_line)
                    .map(|l| (l.id, to_u16(&l.text), to_u16(l.translation())))
            }) else {
                continue;
            };
            if Some(doc_id) != old_tab {
                old_key_line = None;
                last_is_text_tl = false;
            }
            let idx = if let Some(pos) = pending.iter().position(|p| p.id == doc_id) {
                pos
            } else {
                pending.push(PendingDoc {
                    id: doc_id,
                    changes: 0,
                    lines: BTreeMap::new(),
                    changed: BTreeSet::new(),
                });
                pending.len() - 1
            };
            let entry = pending[idx]
                .lines
                .entry(line_id)
                .or_insert_with(|| (orig_text, orig_tl));
            let line_text = if r.translation {
                &mut entry.1
            } else {
                &mut entry.0
            };
            if old_key_line != Some(r.key_line) || r.translation != last_is_text_tl {
                replacement_diff = 0;
                if *line_text != r.text {
                    let id_str = r.id_line.to_string().into_bytes();
                    let mut msg = b"Line ".to_vec();
                    msg.extend_from_slice(&id_str);
                    msg.extend_from_slice(b" cannot be replaced,\nbecause it was edited.");
                    host.log_line(FindLog {
                        kind: FindLogKind::LineEdited,
                        text: msg,
                        first: id_str,
                        second: Vec::new(),
                    });
                    skip_line = true;
                    continue;
                }
                skip_line = false;
            }
            if skip_line {
                continue;
            }
            let reps = self.replace_checked_line(
                host,
                line_text,
                r.start,
                r.length,
                &mut replacement_diff,
            );
            pending[idx].changes += reps;
            if reps > 0 {
                pending[idx].changed.insert(line_id);
            }
            old_tab = Some(doc_id);
            old_key_line = Some(r.key_line);
            last_is_text_tl = r.translation;
        }

        for p in pending {
            if p.changes == 0 {
                continue;
            }
            let ran = if let Some(session) = host.session_mut(p.id) {
                if let Some(draft) = session.draft_line()
                    && p.changed.contains(&draft)
                {
                    session.commit_draft();
                }
                let version = session.next_change_version();
                let touches = p.changed.clone();
                let changed = p.changed;
                let lines_map = p.lines;
                let command = Command::new(
                    b"Replace all".to_vec(),
                    session.revision(),
                    touches,
                    false,
                    move |doc| {
                        for id in &changed {
                            let Some(existing) = doc.line(*id) else {
                                return false;
                            };
                            let Some((text_u16, tl_u16)) = lines_map.get(id) else {
                                return false;
                            };
                            let mut updated = (**existing).clone();
                            updated.text = to_u8(text_u16);
                            updated.set_translation(to_u8(tl_u16));
                            updated.edited = true;
                            updated.change_version = version;
                            if !doc.replace_line(SharedLine::new(updated)) {
                                return false;
                            }
                        }
                        true
                    },
                );
                session.run_on_unlocked(command).is_ok()
            } else {
                false
            };
            if ran {
                host.changed(p.id);
            }
        }
        host.finished();
    }
}

/// The Lines a replacement changes in one file, and the numbers of those it may not.
#[derive(Default)]
struct NativeEdit {
    lines: Vec<Line>,
    count: usize,
    locked: Vec<usize>,
}

impl NativeEdit {
    fn write(
        self,
        host: &mut dyn FindReplaceHost,
        path: &[u8],
        mut session: DocumentSession,
    ) -> usize {
        if !self.locked.is_empty() {
            let rows: Vec<String> = self.locked.iter().map(ToString::to_string).collect();
            host.log_line(FindLog {
                kind: FindLogKind::LinesLocked,
                text: [b"Locked lines stay in ", path].concat(),
                first: path.to_vec(),
                second: rows.join(", ").into_bytes(),
            });
        }
        if self.lines.is_empty() {
            return 0;
        }
        let lines = self.lines;
        let command = Command::new(
            b"Replace all".to_vec(),
            session.revision(),
            BTreeSet::new(),
            false,
            move |doc| {
                let mut lines = lines.into_iter();
                lines.all(|line| doc.replace_line(SharedLine::new(line)))
            },
        );
        if session.run(command).is_err() {
            return 0;
        }
        if !backed_up(host, path) {
            return 0;
        }
        if host.write_native(path, &session) {
            return self.count;
        }
        log_file(host, FindLogKind::CannotWrite, "Cannot write ", path);
        0
    }
}

/// Converts a UTF-16 code-unit offset inside `s` to its UTF-8 byte offset.
pub fn utf16_to_utf8_offset(s: &str, utf16_offset: usize) -> usize {
    utf16_units_to_utf8(s, utf16_offset)
}

const MAX_FIND_IN_SUBS_RECENT: usize = 20;

/// Recent filter patterns and search folders stored in `findInSubs.{recentFilters,recentPaths}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindInSubsHistory {
    pub filters: Vec<Vec<u8>>,
    pub paths: Vec<Vec<u8>>,
}

fn strings_to_recent_bytes(values: Vec<String>) -> Vec<Vec<u8>> {
    values
        .into_iter()
        .filter(|s| !s.is_empty())
        .take(MAX_FIND_IN_SUBS_RECENT)
        .map(String::into_bytes)
        .collect()
}

fn recent_bytes_to_strings(values: &[Vec<u8>]) -> Vec<String> {
    values
        .iter()
        .filter(|b| !b.is_empty())
        .take(MAX_FIND_IN_SUBS_RECENT)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .collect()
}

/// Reads `findInSubs.{recentFilters,recentPaths}` fresh from `settings`.
pub fn load_find_in_subs_history<S: hikari_settings::SettingsStorage>(
    settings: &hikari_settings::Settings<S>,
) -> FindInSubsHistory {
    FindInSubsHistory {
        filters: strings_to_recent_bytes(
            settings.list(hikari_settings::ids::FIND_IN_SUBS_RECENT_FILTERS),
        ),
        paths: strings_to_recent_bytes(
            settings.list(hikari_settings::ids::FIND_IN_SUBS_RECENT_PATHS),
        ),
    }
}

/// Reads `findInSubs.{recentFilters,recentPaths}` fresh from `hub` for `window`.
pub fn load_find_in_subs_history_for_window(
    hub: &hikari_settings::Hub,
    window: hikari_settings::WindowId,
) -> FindInSubsHistory {
    FindInSubsHistory {
        filters: strings_to_recent_bytes(
            hub.list(hikari_settings::ids::FIND_IN_SUBS_RECENT_FILTERS, window),
        ),
        paths: strings_to_recent_bytes(
            hub.list(hikari_settings::ids::FIND_IN_SUBS_RECENT_PATHS, window),
        ),
    }
}

/// Persists `recent.filters` and `recent.paths` into `findInSubs.{recentFilters,recentPaths}`.
pub fn save_find_in_subs_recent<S: hikari_settings::SettingsStorage>(
    settings: &mut hikari_settings::Settings<S>,
    recent: &FindRecent,
) -> Result<(), hikari_settings::SetError> {
    settings.set(
        hikari_settings::ids::FIND_IN_SUBS_RECENT_FILTERS,
        recent_bytes_to_strings(&recent.filters),
    )?;
    settings.set(
        hikari_settings::ids::FIND_IN_SUBS_RECENT_PATHS,
        recent_bytes_to_strings(&recent.paths),
    )
}

/// Persists `recent.filters` and `recent.paths` into `hub`.
pub fn save_find_in_subs_recent_for_hub(
    hub: &mut hikari_settings::Hub,
    recent: &FindRecent,
) -> Result<(), hikari_settings::SetError> {
    hub.set(
        hikari_settings::ids::FIND_IN_SUBS_RECENT_FILTERS,
        recent_bytes_to_strings(&recent.filters),
    )?;
    hub.set(
        hikari_settings::ids::FIND_IN_SUBS_RECENT_PATHS,
        recent_bytes_to_strings(&recent.paths),
    )
}

/// Prepends `filter` and `folder` (deduped, capped at 20) into `findInSubs.{recentFilters,recentPaths}`.
pub fn record_find_in_subs_history<S: hikari_settings::SettingsStorage>(
    settings: &mut hikari_settings::Settings<S>,
    filter: &[u8],
    folder: &[u8],
) -> Result<FindInSubsHistory, hikari_settings::SetError> {
    let mut history = load_find_in_subs_history(settings);
    history.filters = add_recent_selection(history.filters, filter);
    history.paths = add_recent_selection(history.paths, folder);
    settings.set(
        hikari_settings::ids::FIND_IN_SUBS_RECENT_FILTERS,
        recent_bytes_to_strings(&history.filters),
    )?;
    settings.set(
        hikari_settings::ids::FIND_IN_SUBS_RECENT_PATHS,
        recent_bytes_to_strings(&history.paths),
    )?;
    Ok(history)
}

#[cfg(test)]
mod history_tests {
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId};

    use super::{
        FindRecent, load_find_in_subs_history, load_find_in_subs_history_for_window,
        record_find_in_subs_history, save_find_in_subs_recent_for_hub,
    };

    #[test]
    fn find_in_subs_history_dedups_caps_and_roundtrips_through_settings_and_hub() {
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        assert!(load_find_in_subs_history(&settings).filters.is_empty());
        assert!(load_find_in_subs_history(&settings).paths.is_empty());

        for i in 0..25 {
            let filter = format!("*.f{i}");
            let folder = format!("/subs/ep{i}");
            record_find_in_subs_history(&mut settings, filter.as_bytes(), folder.as_bytes())
                .unwrap();
        }
        let capped = load_find_in_subs_history(&settings);
        assert_eq!(capped.filters.len(), 20);
        assert_eq!(capped.paths.len(), 20);
        assert_eq!(capped.filters[0], b"*.f24");
        assert_eq!(capped.paths[0], b"/subs/ep24");

        // Re-recording an existing entry promotes it to front without duplicating.
        let promoted = record_find_in_subs_history(&mut settings, b"*.f10", b"/subs/ep10").unwrap();
        assert_eq!(promoted.filters.len(), 20);
        assert_eq!(promoted.filters[0], b"*.f10");
        assert_eq!(promoted.paths[0], b"/subs/ep10");

        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        let recent = FindRecent {
            filters: vec![b"*.ass".to_vec(), b"*.srt".to_vec()],
            paths: vec![b"/shows/s01".to_vec()],
            ..FindRecent::default()
        };
        save_find_in_subs_recent_for_hub(&mut hub, &recent).unwrap();
        let loaded = load_find_in_subs_history_for_window(&hub, window);
        assert_eq!(loaded.filters, vec![b"*.ass".to_vec(), b"*.srt".to_vec()]);
        assert_eq!(loaded.paths, vec![b"/shows/s01".to_vec()]);
    }
}

#[cfg(test)]
mod fast_path_tests {
    use std::sync::Arc;

    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, DocumentSession, SubtitleDocument};
    use hikari_seams::{
        CompiledRegex, RegexCompileError, RegexEngine, RegexFlags, RegexMatch, RegexMatchError,
    };
    use hikari_subtitle::LineId;
    use regex::RegexBuilder;

    use super::{
        FileWrite, FindAnswer, FindField, FindInText, FindMatchAt, FindQuestion, FindReplace,
        FindReplaceHost, FindReplaceSettings, fold_case_utf16,
    };

    struct MiniRegex;
    struct MiniCompiled(regex::Regex);

    impl RegexEngine for MiniRegex {
        fn compile(
            &self,
            pattern: &str,
            flags: RegexFlags,
        ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
            RegexBuilder::new(pattern)
                .case_insensitive(flags.case_insensitive)
                .multi_line(flags.multiline)
                .dot_matches_new_line(flags.dot_all)
                .unicode(flags.unicode)
                .build()
                .map(|r| Box::new(MiniCompiled(r)) as Box<dyn CompiledRegex>)
                .map_err(|e| RegexCompileError::new(e.to_string(), None))
        }
    }

    impl CompiledRegex for MiniCompiled {
        fn find_at(&self, text: &str, start: usize) -> Result<Option<RegexMatch>, RegexMatchError> {
            if start > text.len() {
                return Ok(None);
            }
            Ok(self.0.find(&text[start..]).map(|m| RegexMatch {
                range: (m.start() + start)..(m.end() + start),
                groups: vec![Some((m.start() + start)..(m.end() + start))],
            }))
        }

        fn find_all(&self, text: &str, out: &mut Vec<RegexMatch>) -> Result<(), RegexMatchError> {
            for m in self.0.find_iter(text) {
                out.push(RegexMatch {
                    range: m.start()..m.end(),
                    groups: vec![Some(m.start()..m.end())],
                });
            }
            Ok(())
        }

        fn replace_all(&self, text: &str, replacement: &str) -> Result<String, RegexMatchError> {
            Ok(self.0.replace_all(text, replacement).into_owned())
        }
    }

    struct MiniHost {
        id: DocumentId,
        session: DocumentSession,
    }

    impl MiniHost {
        fn new(lines: &[(&str, &str)]) -> Self {
            let mut ass = String::from(
                "[Script Info]\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            );
            for (actor, text) in lines {
                ass.push_str(&format!(
                    "Dialogue: 0,0:00:00.00,0:00:01.00,Default,{actor},0,0,0,,{text}\n"
                ));
            }
            let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
            Self {
                id: DocumentId(1),
                session: DocumentSession::new(doc, false),
            }
        }
    }

    impl FindReplaceHost for MiniHost {
        fn current_id(&self) -> Option<DocumentId> {
            Some(self.id)
        }
        fn tab_ids(&self) -> Vec<DocumentId> {
            vec![self.id]
        }
        fn tab_name(&self, _id: DocumentId) -> Option<Vec<u8>> {
            Some(b"test.ass".to_vec())
        }
        fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
            (id == self.id).then_some(&self.session)
        }
        fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
            (id == self.id).then_some(&mut self.session)
        }
        fn ask(&mut self, _q: FindQuestion, expects_answer: bool) -> Option<FindAnswer> {
            expects_answer.then_some(FindAnswer::Ok)
        }
        fn show_line(&mut self, _: DocumentId, _: LineId, _: bool, _: i32, _: usize, _: usize) {}
        fn list_files(&mut self, _: &[u8], _: &[u8], _: bool, _: bool) -> Option<Vec<Vec<u8>>> {
            None
        }
        fn read_file(&mut self, _: &[u8]) -> Option<Vec<u16>> {
            None
        }
        fn file_exists(&mut self, _: &[u8]) -> bool {
            false
        }
        fn backup_file(&mut self, _: &[u8]) -> bool {
            false
        }
        fn write_file(&mut self, _: &[u8], _: &[u16]) -> FileWrite {
            FileWrite::Failed
        }
        fn rewriting_damages(&mut self, _: &[u8]) -> bool {
            false
        }
        fn open_file(&mut self, _: &[u8]) -> Option<Option<DocumentId>> {
            None
        }
    }

    fn hits(fr: &FindReplace) -> Vec<(usize, usize, usize)> {
        fr.results()
            .iter()
            .filter(|r| !r.header)
            .map(|r| (r.key_line, r.start, r.length))
            .collect()
    }

    #[test]
    fn fast_paths_match_utf16_offsets_zero_len_regex_and_unicode_fold_fallbacks() {
        let mut host = MiniHost::new(&[
            ("Hero", "😀 alpha ALPHA"),
            ("Narrator", "café K ſimple {\\b1}alpha{\\b0}"),
            ("Hero", ""),
        ]);

        let mut fr = FindReplace::new(Arc::new(MiniRegex));
        let opts = FindReplaceSettings {
            find: b"alpha".to_vec(),
            match_case: false,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts);
        assert_eq!(hits(&fr), vec![(0, 3, 5), (0, 9, 5), (1, 19, 5)]);

        let opts_cs = FindReplaceSettings {
            find: b"ALPHA".to_vec(),
            match_case: true,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_cs);
        assert_eq!(hits(&fr), vec![(0, 9, 5)]);

        let opts_fold = FindReplaceSettings {
            find: b"simple".to_vec(),
            match_case: false,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_fold);
        assert_eq!(hits(&fr), vec![(1, 7, 6)]);

        let opts_accent = FindReplaceSettings {
            find: "CAFÉ".as_bytes().to_vec(),
            match_case: false,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_accent);
        assert_eq!(hits(&fr), vec![(1, 0, 4)]);
        assert_eq!(fold_case_utf16(&[0xD800, 0xC4]), [0xD800, 0xE4]);

        let opts_re = FindReplaceSettings {
            find: b"alpha".to_vec(),
            regex: true,
            match_case: false,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_re);
        assert_eq!(hits(&fr), vec![(0, 3, 5), (0, 9, 5), (1, 19, 5)]);

        let opts_zero = FindReplaceSettings {
            find: b"\\b".to_vec(),
            regex: true,
            match_case: true,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_zero);
        let line0_zero: Vec<(usize, usize)> = hits(&fr)
            .into_iter()
            .filter(|&(row, _, _)| row == 0)
            .map(|(_, s, l)| (s, l))
            .collect();
        assert_eq!(
            line0_zero,
            vec![
                (3, 0),
                (4, 0),
                (5, 0),
                (6, 0),
                (7, 0),
                (9, 0),
                (10, 0),
                (11, 0),
                (12, 0),
                (13, 0),
            ]
        );
        assert!(hits(&fr).iter().any(|&(row, _, l)| row == 1 && l == 0));

        let opts_outside = FindReplaceSettings {
            find: b"b1".to_vec(),
            in_text: FindInText::OutsideTags,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_outside);
        assert!(hits(&fr).is_empty());

        let opts_inside = FindReplaceSettings {
            find: b"b1".to_vec(),
            in_text: FindInText::InsideTags,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_inside);
        assert_eq!(hits(&fr), vec![(1, 16, 2)]);

        let opts_start = FindReplaceSettings {
            find: b"hero".to_vec(),
            field: FindField::Actor,
            match_at: FindMatchAt::Start,
            ..FindReplaceSettings::default()
        };
        fr.find_all_in_current(&mut host, &opts_start);
        assert_eq!(hits(&fr), vec![(0, 0, 4), (2, 0, 4)]);
    }
}
