mod common;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

use common::TestRegexEngine;
use hikari_ass::load_ass;
use hikari_document::{Command, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{Line, LineId, LineVisibility, SharedLine};
use hikari_tools::{
    FindAnswer, FindField, FindInText, FindLines, FindLog, FindLogKind, FindMatchAt, FindQuestion,
    FindQuestionInfo, FindQuestionKind, FindRecent, FindReplace, FindReplaceHost,
    FindReplaceSettings, FindScope, find_replace_from_options, find_replace_options,
};
use serde_json::{Value, json};

const K_HEADER: &str = "\
[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize\nStyle: Default,Arial,20\nStyle: Sign,Arial,20\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

const K_LINES: &str = "\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,Anna,0,0,0,,Hello hello\n\
Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,hello sign\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Sign,Bob,0,0,0,fx,{\\i1}hello{\\b1}\n\
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,the end hello\n";

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn s(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn u16_vec(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn u16_str(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

struct DocEntry {
    id: DocumentId,
    session: DocumentSession,
    name: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    document: DocumentId,
    line: LineId,
    keep_selection: bool,
    role: i32,
    start: usize,
    end: usize,
}

struct TestHost {
    docs: Vec<DocEntry>,
    next_id: u64,
    target: usize,
    questions: Vec<FindQuestion>,
    answers: VecDeque<FindAnswer>,
    logs: Vec<String>,
    shown: Vec<Shown>,
    hidden_ids: BTreeSet<LineId>,
    files: BTreeMap<Vec<u8>, Vec<u16>>,
    listed: Vec<Vec<u8>>,
    folder_valid: bool,
    backups: Vec<Vec<u8>>,
    writes: Vec<(Vec<u8>, Vec<u16>)>,
    opened: Vec<Vec<u8>>,
    unwritable: BTreeSet<Vec<u8>>,
    hold: bool,
    finished_count: usize,
    open_answer: Option<DocumentId>,
    hold_open: bool,
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            docs: Vec::new(),
            next_id: 1,
            target: 0,
            questions: Vec::new(),
            answers: VecDeque::new(),
            logs: Vec::new(),
            shown: Vec::new(),
            hidden_ids: BTreeSet::new(),
            files: BTreeMap::new(),
            listed: Vec::new(),
            folder_valid: true,
            backups: Vec::new(),
            writes: Vec::new(),
            opened: Vec::new(),
            unwritable: BTreeSet::new(),
            hold: false,
            finished_count: 0,
            open_answer: None,
            hold_open: false,
        }
    }
}

impl TestHost {
    fn add(&mut self, text: &str, name: &str) -> usize {
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        let idx = self.docs.len();
        self.docs.push(DocEntry {
            id,
            session: DocumentSession::new(load_doc(text), false),
            name: name.as_bytes().to_vec(),
        });
        idx
    }

    fn session_at(&self, idx: usize) -> &DocumentSession {
        &self.docs[idx].session
    }

    fn session_at_mut(&mut self, idx: usize) -> &mut DocumentSession {
        &mut self.docs[idx].session
    }

    fn row(&self, doc_idx: usize, row_idx: usize) -> LineId {
        self.docs[doc_idx]
            .session
            .document()
            .lines()
            .nth(row_idx)
            .unwrap()
            .id
    }

    fn texts(&self, doc_idx: usize) -> Vec<String> {
        self.docs[doc_idx]
            .session
            .document()
            .lines()
            .map(|l| s(&l.text))
            .collect()
    }

    fn select(&mut self, doc_idx: usize, rows: &[usize], active: usize) {
        let ids: BTreeSet<LineId> = rows.iter().map(|&r| self.row(doc_idx, r)).collect();
        let act = self.row(doc_idx, active);
        self.docs[doc_idx].session.set_selection(Selection {
            active: Some(act),
            selected: ids,
            anchor: Some(act),
            extent: None,
        });
    }

    fn edit_line(
        &mut self,
        doc_idx: usize,
        row_idx: usize,
        f: impl Fn(&mut Line) + Send + Sync + 'static,
    ) {
        let line_id = self.row(doc_idx, row_idx);
        let rev = self.docs[doc_idx].session.revision();
        let cmd = Command::new(
            b"e".to_vec(),
            rev,
            BTreeSet::from([line_id]),
            false,
            move |doc| {
                let Some(existing) = doc.line(line_id) else {
                    return false;
                };
                let mut cloned = (**existing).clone();
                f(&mut cloned);
                doc.replace_line(SharedLine::new(cloned))
            },
        );
        let _ = self.docs[doc_idx].session.run(cmd);
    }

    fn last_match(&self, doc_idx: usize) -> (usize, i32, usize, usize) {
        let sh = self.shown.last().unwrap();
        let r = self.docs[doc_idx]
            .session
            .document()
            .lines()
            .position(|l| l.id == sh.line)
            .unwrap_or(99);
        (r, sh.role, sh.start, sh.end)
    }
}

impl FindReplaceHost for TestHost {
    fn current_id(&self) -> Option<DocumentId> {
        self.docs.get(self.target).map(|d| d.id)
    }

    fn tab_ids(&self) -> Vec<DocumentId> {
        self.docs.iter().map(|d| d.id).collect()
    }

    fn tab_name(&self, id: DocumentId) -> Option<Vec<u8>> {
        self.docs
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.docs.iter().find(|d| d.id == id).map(|d| &d.session)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.docs
            .iter_mut()
            .find(|d| d.id == id)
            .map(|d| &mut d.session)
    }

    fn action_line_visible(&self, _id: DocumentId, line: LineId) -> bool {
        !self.hidden_ids.contains(&line)
    }

    fn ask(&mut self, question: FindQuestion, expects_answer: bool) -> Option<FindAnswer> {
        self.questions.push(question);
        if !expects_answer {
            return None;
        }
        if self.hold {
            return None;
        }
        Some(self.answers.pop_front().unwrap_or(FindAnswer::Ok))
    }

    fn log_line(&mut self, line: FindLog) {
        self.logs.push(s(&line.text));
    }

    fn show_line(
        &mut self,
        document: DocumentId,
        line: LineId,
        keep_selection: bool,
        role: i32,
        start: usize,
        end: usize,
    ) {
        if let Some(pos) = self.docs.iter().position(|d| d.id == document) {
            self.target = pos;
        }
        let session = &mut self.docs[self.target].session;
        let mut sel = session.selection().clone();
        if !keep_selection {
            sel.selected.clear();
            sel.selected.insert(line);
        }
        sel.active = Some(line);
        session.set_selection(sel);
        self.shown.push(Shown {
            document,
            line,
            keep_selection,
            role,
            start,
            end,
        });
    }

    fn finished(&mut self) {
        self.finished_count += 1;
    }

    fn list_files(
        &mut self,
        _folder: &[u8],
        filter: &[u8],
        _subfolders: bool,
        _hidden: bool,
    ) -> Option<Vec<Vec<u8>>> {
        if !self.folder_valid {
            return None;
        }
        let ext = if filter.len() > 1 {
            &filter[1..]
        } else {
            &[][..]
        };
        let mut out = Vec::new();
        for p in &self.listed {
            if filter.is_empty() || filter == b"*" || p.ends_with(ext) {
                out.push(p.clone());
            }
        }
        Some(out)
    }

    fn read_file(&mut self, path: &[u8]) -> Option<Vec<u16>> {
        self.files.get(path).filter(|t| !t.is_empty()).cloned()
    }

    fn file_exists(&mut self, path: &[u8]) -> bool {
        self.files.contains_key(path)
    }

    fn backup_file(&mut self, path: &[u8]) -> bool {
        self.backups.push(path.to_vec());
        true
    }

    fn write_file(&mut self, path: &[u8], text: &[u16]) -> bool {
        if self.unwritable.contains(path) {
            return false;
        }
        self.writes.push((path.to_vec(), text.to_vec()));
        self.files.insert(path.to_vec(), text.to_vec());
        true
    }

    fn open_file(&mut self, path: &[u8]) -> Option<Option<DocumentId>> {
        self.opened.push(path.to_vec());
        if self.hold_open {
            return None;
        }
        Some(self.open_answer)
    }
}

fn setup_find() -> (TestHost, FindReplace, FindReplaceSettings) {
    let mut host = TestHost::default();
    host.add(&format!("{K_HEADER}{K_LINES}"), "a.ass");
    let fr = FindReplace::new(TestRegexEngine::arc(), None);
    let window = FindReplaceSettings {
        replace_shown: false,
        ..FindReplaceSettings::default()
    };
    (host, fr, window)
}

fn setup_files() -> (TestHost, FindReplace, FindReplaceSettings) {
    let (mut host, fr, mut window) = setup_find();
    window.scope = FindScope::Folder;
    window.replace_shown = true;
    window.folder = b"/subs".to_vec();
    host.files.insert(
        b"/subs/a.ass".to_vec(),
        u16_vec(
            "[Script Info]\nTitle: x\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
             MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello cat   \n\
             Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,a cat comment\n\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,no match\n",
        ),
    );
    host.files.insert(
        b"/subs/b.srt".to_vec(),
        u16_vec(
            "1\n00:00:01,000 --> 00:00:02,000\nfirst cat\nsecond\n\n2\n\
             00:00:03,000 --> 00:00:04,000\nnothing\n",
        ),
    );
    host.files
        .insert(b"/subs/c.txt".to_vec(), u16_vec("plain cat line\nother\n"));
    host.files.insert(
        b"/subs/d.ass".to_vec(),
        u16_vec("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,dog\n"),
    );
    host.files
        .insert(b"/subs/video.mkv".to_vec(), u16_vec("cat"));
    host.listed = vec![
        b"/subs/a.ass".to_vec(),
        b"/subs/d.ass".to_vec(),
        b"/subs/b.srt".to_vec(),
        b"/subs/c.txt".to_vec(),
        b"/subs/video.mkv".to_vec(),
    ];
    (host, fr, window)
}

// parity: FindReplaceOptions.ReadTheLegacyBits
#[test]
fn read_the_legacy_bits() {
    let mut s = find_replace_from_options(16 | 64 | 1024 | 2048 | 1 | 2 | (1 << 14) | (1 << 16));
    assert_eq!(s.field, FindField::Style);
    assert_eq!(s.lines, FindLines::FromSelection);
    assert!(s.match_case);
    assert!(s.regex);
    assert!(s.include_comments);
    assert_eq!(s.in_text, FindInText::InsideTags);
    s = find_replace_from_options(0);
    assert_eq!(s.field, FindField::Text);
    assert_eq!(s.lines, FindLines::All);
    assert_eq!(s.match_at, FindMatchAt::Anywhere);
    assert_eq!(s.in_text, FindInText::All);
    s = find_replace_from_options(4 | 8 | (1 << 15) | (1 << 16));
    assert_eq!(s.match_at, FindMatchAt::End);
    assert_eq!(s.in_text, FindInText::OutsideTags);
    s = find_replace_from_options(4096);
    assert!(s.subfolders);
    assert!(!s.hidden_folders);
    s = find_replace_from_options(8192);
    assert!(!s.subfolders);
    assert!(s.hidden_folders);
}

// parity: FindReplaceOptions.EveryValueRoundTrips
#[test]
fn every_value_round_trips() {
    let mut s = FindReplaceSettings {
        field: FindField::Actor,
        lines: FindLines::Selected,
        match_at: FindMatchAt::End,
        in_text: FindInText::OutsideTags,
        subfolders: true,
        ..FindReplaceSettings::default()
    };
    assert_eq!(find_replace_options(&s), 128 | 1024 | 8 | (1 << 15) | 4096);
    s.lines = FindLines::All;
    s.include_comments = true;
    s.hidden_folders = true;
    s.match_at = FindMatchAt::Start;
    s.in_text = FindInText::InsideTags;
    let back = find_replace_from_options(find_replace_options(&s));
    assert_eq!(back.field, s.field);
    assert_eq!(back.lines, s.lines);
    assert_eq!(back.match_at, s.match_at);
    assert_eq!(back.in_text, s.in_text);
    assert!(back.include_comments);
    assert!(back.subfolders);
    assert!(back.hidden_folders);
}

// parity: Find.NextWalksMatchesSkippingCommentsAndSelectsTheRow
#[test]
fn next_walks_matches_skipping_comments_and_selects_the_row() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"HELLO".to_vec();
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    assert_eq!(
        host.session_at(0).selection().selected,
        BTreeSet::from([host.row(0, 0)])
    );
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 6, 11));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 5, 10));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    assert!(host.questions.is_empty());
    assert_eq!(s(&fr.recent().finds[0]), "HELLO");
}

// parity: Find.WrapsFromTheSelectionWithoutAskingAndReportsNothingFound
#[test]
fn wraps_from_the_selection_without_asking_and_reports_nothing_found() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    window.lines = FindLines::FromSelection;
    host.select(0, &[2], 2);
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 5, 10));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    assert!(host.questions.is_empty());
    window.find = b"zzz".to_vec();
    let finished = host.finished_count;
    fr.find(&mut host, &window);
    assert_eq!(host.questions.len(), 1);
    assert_eq!(host.questions[0].kind, FindQuestionKind::Message);
    assert_eq!(host.questions[0].info, FindQuestionInfo::NotFound);
    assert_eq!(
        s(&host.questions[0].text),
        "Could not find the specified phrase \"zzz\"."
    );
    assert_eq!(host.finished_count, finished + 1);
    assert!(!fr.busy());
}

// parity: Find.PreviousWalksBackAndWrapsToTheLastMatch
#[test]
fn previous_walks_back_and_wraps_to_the_last_match() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    fr.find_previous(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    fr.find_previous(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 5, 10));
    fr.find_previous(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 6, 11));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 5, 10));
    fr.find_previous_again(&mut host);
    assert_eq!(host.last_match(0), (0, 1, 6, 11));
    fr.find_previous_again(&mut host);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    fr.find_previous_again(&mut host);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    assert!(host.questions.is_empty());
    assert_eq!(s(&fr.recent().finds[0]), "hello");
    window.find = b"zzz".to_vec();
    fr.find_previous(&mut host, &window);
    assert_eq!(host.questions.len(), 1);
    assert_eq!(host.questions[0].info, FindQuestionInfo::NotFound);
}

// parity: Find.PreviousStartsFromTheActiveLineAfterANewPhrase
#[test]
fn previous_starts_from_the_active_line_after_a_new_phrase() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"end".to_vec();
    host.select(0, &[3], 3);
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 4, 7));
    window.find = b"hello".to_vec();
    host.select(0, &[2], 2);
    fr.find_previous(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 6, 11));
}

// parity: Find.CountFollowsWhatNextWalksAndPlacesTheLastMatch
#[test]
fn count_follows_what_next_walks_and_places_the_last_match() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    assert_eq!(fr.count(&mut host, &window).total, 4);
    assert_eq!(fr.count(&mut host, &window).current, 0);
    fr.find(&mut host, &window);
    fr.find(&mut host, &window);
    assert_eq!(fr.count(&mut host, &window).total, 4);
    assert_eq!(fr.count(&mut host, &window).current, 2);
    window.include_comments = true;
    assert_eq!(fr.count(&mut host, &window).total, 5);
    window.include_comments = false;
    window.in_text = FindInText::InsideTags;
    assert_eq!(fr.count(&mut host, &window).total, 0);
    window.in_text = FindInText::All;
    window.styles = b"Sign".to_vec();
    assert_eq!(fr.count(&mut host, &window).total, 1);
    window.styles.clear();
    window.find = b"hel".to_vec();
    assert_eq!(fr.count(&mut host, &window).total, 4);
    assert_eq!(fr.count(&mut host, &window).current, 0);
    window.find = b"(".to_vec();
    window.regex = true;
    assert_eq!(fr.count(&mut host, &window).total, 0);
    window.scope = FindScope::Folder;
    window.find = b"hello".to_vec();
    window.regex = false;
    assert_eq!(fr.count(&mut host, &window).total, 0);
    assert!(host.questions.is_empty());
    assert!(host.logs.is_empty());
    assert_eq!(host.shown.len(), 2);
}

// parity: Find.CountOfEmptyMatchesEnds
#[test]
fn count_of_empty_matches_ends() {
    let (mut host, fr, mut window) = setup_find();
    window.find = b"x*".to_vec();
    window.regex = true;
    assert_eq!(fr.count(&mut host, &window).total, 12 + 16 + 14);
    window.find.clear();
    window.regex = false;
    window.match_at = FindMatchAt::End;
    assert_eq!(fr.count(&mut host, &window).total, 3);
}

// parity: Find.PatternErrorNamesTheProblemWithoutLogging
#[test]
fn pattern_error_names_the_problem_without_logging() {
    let (mut host, fr, mut window) = setup_find();
    window.find = b"(hel+o".to_vec();
    assert!(fr.pattern_error(&mut host, &window).is_empty());
    window.regex = true;
    assert!(!fr.pattern_error(&mut host, &window).is_empty());
    window.find = b"hel+o".to_vec();
    assert!(fr.pattern_error(&mut host, &window).is_empty());
    assert!(host.logs.is_empty());
}

// parity: Find.TranslationModeMarksTheOriginalOrTheTranslation
#[test]
fn translation_mode_marks_the_original_or_the_translation() {
    let (mut host, mut fr, mut window) = setup_find();
    host.add(
        "[Script Info]\nTLMode: Yes\nTLMode Style: TLmode\n\n[V4+ Styles]\nFormat: Name\nStyle: Default\nStyle: \
         TLmode\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,aaa orig\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated aa\n",
        "tl.ass",
    );
    host.target = 1;
    window.find = b"aa".to_vec();
    fr.find(&mut host, &window);
    assert_eq!(host.shown.len(), 1);
    assert_eq!(host.shown[0].role, 0);
    assert_eq!(host.shown[0].start, 0);
    assert_eq!(host.shown[0].end, 2);
    fr.find(&mut host, &window);
    assert_eq!(host.shown[1].role, 1);
    assert_eq!(host.shown[1].start, 11);
    assert_eq!(host.shown[1].end, 13);
    window.replace_shown = true;
    window.replace = b"b".to_vec();
    fr.replace(&mut host, &window);
    let line = host.session_at(1).document().lines().next().unwrap();
    assert_eq!(s(&line.text), "aaa orig");
    assert_eq!(s(&line.translation), "translated b");
}

// parity: Find.BeginningOfTextWithoutRegexFindsTheFirstMatchAnywhere
#[test]
fn beginning_of_text_without_regex_finds_the_first_match_anywhere() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    window.match_at = FindMatchAt::Start;
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 5, 10));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    window.regex = true;
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    assert!(host.questions.is_empty());
}

// parity: Find.EndOfTextAndRegexOnTheRestOfTheText
#[test]
fn end_of_text_and_regex_on_the_rest_of_the_text() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"HELLO".to_vec();
    window.match_at = FindMatchAt::End;
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 6, 11));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    window = FindReplaceSettings::default();
    window.find = b"^l".to_vec();
    window.regex = true;
    host.edit_line(0, 0, |l| l.text = b"lll".to_vec());
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 1));
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 1, 2));
}

// parity: Find.SkipTagsChecksOnlyTheFirstMatchOfALine
#[test]
fn skip_tags_checks_only_the_first_match_of_a_line() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"b".to_vec();
    window.include_comments = true;
    window.in_text = FindInText::OutsideTags;
    window.lines = FindLines::FromSelection;
    host.select(0, &[2], 2);
    fr.find(&mut host, &window);
    assert!(host.shown.is_empty());
    window.in_text = FindInText::InsideTags;
    fr.reset();
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 12, 13));
}

// parity: Find.StylesOrSelectedLinesAndTheStylesQuestion
#[test]
fn styles_or_selected_lines_and_the_styles_question() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    window.styles = b"Sign".to_vec();
    window.lines = FindLines::Selected;
    host.select(0, &[0], 0);
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    assert_eq!(
        host.session_at(0).selection().selected,
        BTreeSet::from([host.row(0, 0)])
    );
    fr.find(&mut host, &window);
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (2, 1, 5, 10));

    let mut w = FindReplaceSettings {
        find: b"hello".to_vec(),
        styles: b"Sign,Nope,Gone".to_vec(),
        ..FindReplaceSettings::default()
    };
    host.answers = VecDeque::from([FindAnswer::No]);
    let mut asked = host.questions.len();
    fr.find(&mut host, &w);
    assert_eq!(host.questions[asked].kind, FindQuestionKind::Styles);
    assert_eq!(s(&host.questions[asked].argument), "Nope, Gone,");
    asked = host.questions.len();
    fr.find(&mut host, &w);
    for q in &host.questions[asked..] {
        assert_ne!(q.kind, FindQuestionKind::Styles);
    }

    w.styles = b"Nope".to_vec();
    host.answers = VecDeque::from([FindAnswer::Cancel]);
    let shown_before = host.shown.len();
    asked = host.questions.len();
    fr.find(&mut host, &w);
    assert_eq!(host.questions.len(), asked + 1);
    assert_eq!(
        host.questions.last().unwrap().kind,
        FindQuestionKind::NoStyles
    );
    assert_eq!(host.shown.len(), shown_before);

    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.find(&mut host, &w);
    assert_eq!(fr.window().styles, b"");

    let mut other = FindReplace::new(TestRegexEngine::arc(), None);
    w.styles = b"Sign,Nope".to_vec();
    host.answers = VecDeque::from([FindAnswer::Ok]);
    other.find(&mut host, &w);
    assert_eq!(other.window().styles, b"Sign");
}

// parity: Find.InvalidRegularExpressionIsLoggedAndFindsNothing
#[test]
fn invalid_regular_expression_is_logged_and_finds_nothing() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"(".to_vec();
    window.regex = true;
    fr.find(&mut host, &window);
    assert!(host.shown.is_empty());
    assert!(host.questions.is_empty());
    assert_eq!(host.logs.len(), 1);
    assert!(host.logs[0].starts_with("Invalid regular expression '(':"));
}

// parity: Find.RegularExpressionsRunAsWxRegExOverPcre2
#[test]
fn regular_expressions_run_as_wx_reg_ex_over_pcre2() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"(?<=hel)LO".to_vec();
    window.regex = true;
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 3, 5));
    assert!(host.logs.is_empty());

    host.add(
        &format!("{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,żółw ŁÓDŹ\n"),
        "u.ass",
    );
    host.target = 1;
    window.find = "łódź".as_bytes().to_vec();
    fr.find(&mut host, &window);
    assert_eq!(host.shown.len(), 2);
    assert_eq!(host.shown[1].start, 5);
    assert_eq!(host.shown[1].end, 9);
    window.match_case = true;
    fr.find(&mut host, &window);
    assert_eq!(host.shown.len(), 2);
    assert_eq!(
        host.questions.last().unwrap().info,
        FindQuestionInfo::NotFound
    );
    assert_eq!(
        s(&host.session_at(1).document().lines().next().unwrap().text),
        "żółw ŁÓDŹ"
    );

    host.add(
        "[Script Info]\nTLMode: Yes\nTLMode Style: TLmode\n\n[V4+ Styles]\nFormat: Name\nStyle: Default\nStyle: \
         TLmode\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,aaa orig\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated aa\n",
        "tl.ass",
    );
    host.target = 2;
    window.match_case = false;
    window.find = b"orig.translated".to_vec();
    fr.find(&mut host, &window);
    assert_eq!(host.shown.len(), 3);
    assert_eq!(host.shown[2].role, 0);
    assert_eq!(host.shown[2].start, 4);
    assert_eq!(host.shown[2].end, 19);
}

// parity: Find.RegexMatchErrorsAreLoggedAsNoMatch
#[test]
fn regex_match_errors_are_logged_as_no_match() {
    let (mut host, mut fr, mut window) = setup_find();
    host.add(
        &format!(
            "{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{}b\n",
            "a".repeat(40)
        ),
        "long.ass",
    );
    host.target = 1;
    window.find = b"(a+)+$".to_vec();
    window.regex = true;
    fr.find(&mut host, &window);
    assert!(host.shown.is_empty());
    assert!(!host.logs.is_empty());
    assert!(
        host.logs[0].starts_with("Failed to find match for regular expression: "),
        "{}",
        host.logs[0]
    );
    assert_eq!(
        host.questions.last().unwrap().info,
        FindQuestionInfo::NotFound
    );
    window.replace_shown = true;
    window.replace = b"x".to_vec();
    fr.replace_all(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 0 times.");
    fr.find_all_in_current(&mut host, &window);
    assert!(fr.results().is_empty());
}

// parity: Find.EmptyRegexMatchesMoveOnInsteadOfHanging
#[test]
fn empty_regex_matches_move_on_instead_of_hanging() {
    let (mut host, mut fr, mut window) = setup_find();
    host.add(
        &format!("{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ab\n"),
        "e.ass",
    );
    host.target = 1;
    window.replace_shown = true;
    window.find = b"x*".to_vec();
    window.regex = true;
    window.replace = b"-".to_vec();
    fr.replace_all(&mut host, &window);
    assert_eq!(
        s(&host.session_at(1).document().lines().next().unwrap().text),
        "-ab"
    );
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 1 times.");
    window.replace_shown = false;
    window.find = b"b*".to_vec();
    fr.find_all_in_current(&mut host, &window);
    assert!(!fr.results().is_empty());
    fr.replace_checked(&mut host, b"+");
    assert!(!s(&host.session_at(1).document().lines().next().unwrap().text).is_empty());
}

// parity: Find.ReplaceNextReplacesTheMatchAsOneStepAndMovesOn
#[test]
fn replace_next_replaces_the_match_as_one_step_and_moves_on() {
    let (mut host, mut fr, mut window) = setup_find();
    window.replace_shown = true;
    window.find = b"hello".to_vec();
    window.replace = b"bye".to_vec();
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(0)[0], "bye hello");
    assert_eq!(
        s(&host.session_at(0).history_steps().last().unwrap().name),
        "Replace"
    );
    assert_eq!(host.last_match(0), (0, 1, 4, 9));
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(0)[0], "bye bye");
    assert_eq!(host.last_match(0), (2, 1, 5, 10));
    assert_eq!(host.session_at(0).history_size(), 3);
    window.find = b"(h)ello".to_vec();
    window.regex = true;
    window.replace = b"\\1i".to_vec();
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(0)[2], "{\\i1}hi{\\b1}");
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    host.select(0, &[0], 0);
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(0)[3], "the end hi");
    assert_eq!(
        host.questions.last().unwrap().info,
        FindQuestionInfo::NotFound
    );
    let asked = host.questions.len();
    fr.find_next(&mut host);
    assert_eq!(host.questions.len(), asked + 1);
}

// parity: Find.ReplaceNextNeverReplacesAStaleMatch
#[test]
fn replace_next_never_replaces_a_stale_match() {
    let (mut host, mut fr, mut window) = setup_find();
    host.add(
        &format!("{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,cat dog cat x\n"),
        "s.ass",
    );
    host.target = 1;
    window.replace_shown = true;
    window.find = b"cat".to_vec();
    window.replace = b"c".to_vec();
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(1)[0], "c dog cat x");
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(1)[0], "c dog c x");
    assert_eq!(
        host.questions.last().unwrap().info,
        FindQuestionInfo::NotFound
    );
    let steps = host.session_at(1).history_size();
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(1)[0], "c dog c x");
    assert_eq!(host.session_at(1).history_size(), steps);
    host.edit_line(1, 0, |l| l.text = b"cat".to_vec());
    fr.find(&mut host, &window);
    assert_eq!(host.shown.last().unwrap().start, 0);
    host.edit_line(1, 0, |l| l.text = b"xyz cat".to_vec());
    fr.replace(&mut host, &window);
    assert_eq!(host.texts(1)[0], "xyz c");
}

// parity: Find.QuestionsWaitWithoutBlockingAndRefuseOtherWork
#[test]
fn questions_wait_without_blocking_and_refuse_other_work() {
    let (mut host, mut fr, mut window) = setup_find();
    host.hold = true;
    window.find = b"zzz".to_vec();
    window.styles = b"Sign,Nope".to_vec();
    fr.find(&mut host, &window);
    assert!(fr.busy());
    assert_eq!(host.questions.len(), 1);
    assert_eq!(host.questions[0].kind, FindQuestionKind::Styles);
    let finished = host.finished_count;
    fr.find_next(&mut host);
    fr.find(&mut host, &window);
    window.replace_shown = true;
    fr.replace_all(&mut host, &window);
    fr.replace_checked(&mut host, b"x");
    assert_eq!(host.questions.len(), 1);
    assert_eq!(host.finished_count, finished);
    host.hold = false;
    fr.answer(&mut host, FindAnswer::Yes);
    assert!(!fr.busy());
    assert_eq!(
        host.questions.last().unwrap().kind,
        FindQuestionKind::Message
    );
    assert_eq!(
        host.questions.last().unwrap().info,
        FindQuestionInfo::NotFound
    );
    assert_eq!(host.finished_count, finished + 1);
    fr.answer(&mut host, FindAnswer::Yes);
    assert_eq!(host.finished_count, finished + 1);
}

// parity: Find.ADocumentClosedDuringAQuestionIsNotTouched
#[test]
fn a_document_closed_during_a_question_is_not_touched() {
    let (mut host, mut fr, mut window) = setup_find();
    host.hold = true;
    window.replace_shown = true;
    window.find = b"hello".to_vec();
    window.replace = b"X".to_vec();
    window.styles = b"Nope".to_vec();
    fr.replace_all(&mut host, &window);
    assert!(fr.busy());
    assert_eq!(
        host.questions.last().unwrap().kind,
        FindQuestionKind::NoStyles
    );
    let closed = host.docs.remove(0);
    fr.answer(&mut host, FindAnswer::Yes);
    assert!(!fr.busy());
    assert_eq!(
        s(&closed.session.document().lines().next().unwrap().text),
        "Hello hello"
    );
    assert_eq!(closed.session.history_size(), 1);
}

// parity: Find.FromSelectedWithOnlyHiddenLinesSelectedStartsThere
#[test]
fn from_selected_with_only_hidden_lines_selected_starts_there() {
    let (mut host, mut fr, mut window) = setup_find();
    host.edit_line(0, 2, |l| l.visibility = LineVisibility::Hidden);
    window.find = b"hello".to_vec();
    window.lines = FindLines::FromSelection;
    host.select(0, &[2], 2);
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
    fr.reset();
    host.select(0, &[0, 2], 0);
    fr.find(&mut host, &window);
    assert_eq!(host.last_match(0), (0, 1, 0, 5));
    host.select(0, &[2], 2);
    fr.find_all_in_current(&mut host, &window);
    assert_eq!(fr.results().len(), 2);
    assert_eq!(fr.results()[1].key_line, 3);
    window.replace_shown = true;
    window.replace = b"X".to_vec();
    fr.replace_all(&mut host, &window);
    // MUST KILL: the test Host ignores filtering, so the hidden row 2 is replaced too.
    assert_eq!(
        host.texts(0),
        vec!["Hello hello", "hello sign", "{\\i1}X{\\b1}", "the end X"]
    );
}

// parity: Find.ReplaceAllIsOneStepWithTheLegacyCount
#[test]
fn replace_all_is_one_step_with_the_legacy_count() {
    let (mut host, mut fr, mut window) = setup_find();
    window.replace_shown = true;
    window.find = b"hello".to_vec();
    window.replace = b"bye".to_vec();
    fr.replace_all(&mut host, &window);
    assert_eq!(
        host.texts(0),
        vec!["bye bye", "hello sign", "{\\i1}bye{\\b1}", "the end bye"]
    );
    assert_eq!(host.session_at(0).history_size(), 2);
    assert_eq!(
        s(&host.session_at(0).history_steps().last().unwrap().name),
        "Replace all"
    );
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 4 times.");
    assert_eq!(s(&fr.recent().replacements[0]), "bye");
    host.session_at_mut(0).undo();
    assert_eq!(host.texts(0)[0], "Hello hello");
    window.find = b"zzz".to_vec();
    fr.replace_all(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 0 times.");
    assert_eq!(host.session_at(0).history_size(), 2);
}

// parity: Find.ReplaceAllScopesStylesHiddenAndComments
#[test]
fn replace_all_scopes_styles_hidden_and_comments() {
    let (mut host, mut fr, mut window) = setup_find();
    window.replace_shown = true;
    window.find = b"hello".to_vec();
    window.replace = b"X".to_vec();
    window.include_comments = true;
    window.styles = b"Sign".to_vec();
    window.lines = FindLines::Selected;
    host.select(0, &[0, 2], 0);
    fr.replace_all(&mut host, &window);
    assert_eq!(
        host.texts(0),
        vec![
            "Hello hello",
            "hello sign",
            "{\\i1}X{\\b1}",
            "the end hello"
        ]
    );
    window.styles.clear();
    window.lines = FindLines::FromSelection;
    host.select(0, &[1], 1);
    fr.replace_all(&mut host, &window);
    assert_eq!(
        host.texts(0),
        vec!["Hello hello", "X sign", "{\\i1}X{\\b1}", "the end X"]
    );
    host.session_at_mut(0).undo();
    host.session_at_mut(0).undo();
    let hidden = host.row(0, 3);
    host.hidden_ids.insert(hidden);
    window.lines = FindLines::All;
    fr.replace_all(&mut host, &window);
    assert_eq!(host.texts(0)[3], "the end hello");
    assert_eq!(host.texts(0)[0], "X X");
}

// parity: Find.ReplaceAllAnchoredRegexReplacesNothingAndThePatternLengthQuirk
#[test]
fn replace_all_anchored_regex_replaces_nothing_and_the_pattern_length_quirk() {
    let (mut host, mut fr, mut window) = setup_find();
    window.replace_shown = true;
    window.replace = b"X".to_vec();
    window.find = b"hello".to_vec();
    window.regex = true;
    window.match_at = FindMatchAt::End;
    fr.replace_all(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 0 times.");
    window.regex = false;
    window.match_at = FindMatchAt::Start;
    window.find = b"the".to_vec();
    fr.replace_all(&mut host, &window);
    assert_eq!(host.texts(0)[3], "X end hello");
    window.match_at = FindMatchAt::End;
    window.find.clear();
    window.replace = b"!".to_vec();
    fr.replace_all(&mut host, &window);
    assert_eq!(host.texts(0)[0], "Hello hello!");
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 3 times.");
    window = FindReplaceSettings {
        replace_shown: true,
        find: b"(l)".to_vec(),
        regex: true,
        replace: b"L".to_vec(),
        lines: FindLines::Selected,
        ..FindReplaceSettings::default()
    };
    host.select(0, &[0], 0);
    fr.replace_all(&mut host, &window);
    assert_eq!(host.texts(0)[0], "HeLlo heLlo!");
}

// parity: Find.ReplaceInAllOpenDocumentsIsOneStepEach
#[test]
fn replace_in_all_open_documents_is_one_step_each() {
    let (mut host, mut fr, mut window) = setup_find();
    host.add(
        &format!("{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,hello again\n"),
        "b.ass",
    );
    window.replace_shown = true;
    window.find = b"hello".to_vec();
    window.replace = b"bye".to_vec();
    fr.replace_in_all_opened(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 5 times.");
    assert_eq!(
        s(&host.session_at(0).history_steps().last().unwrap().name),
        "Replace all"
    );
    assert_eq!(
        s(&host.session_at(1).history_steps().last().unwrap().name),
        "Replace all"
    );
    assert_eq!(host.texts(1)[0], "bye again");
}

// parity: Find.AllTabsReplacementsNeverWriteTheProtectedReference
#[test]
fn all_tabs_replacements_never_write_the_protected_reference() {
    let (mut host, mut fr, mut window) = setup_find();
    let idx = host.add(
        &format!("{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,hello again\n"),
        "b.ass",
    );
    host.session_at_mut(idx).set_protected(true);
    window.replace_shown = true;
    window.find = b"hello".to_vec();
    window.replace = b"bye".to_vec();
    fr.replace_in_all_opened(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 4 times.");
    assert_eq!(
        s(&host.session_at(0).history_steps().last().unwrap().name),
        "Replace all"
    );
    assert_eq!(host.session_at(idx).history_size(), 1);
    assert!(!host.session_at(idx).is_dirty());
    assert_eq!(host.texts(idx)[0], "hello again");
    window = FindReplaceSettings {
        find: b"again".to_vec(),
        ..FindReplaceSettings::default()
    };
    fr.find_in_all_opened(&mut host, &window);
    assert!(
        fr.results()
            .iter()
            .any(|r| r.document == Some(DocumentId(2)))
    );
    fr.replace_checked(&mut host, b"bye");
    assert_eq!(host.session_at(idx).history_size(), 1);
    assert_eq!(host.texts(idx)[0], "hello again");
}

// parity: Find.FindAllListsOverlappingMatchesWithShownRowNumbers
#[test]
fn find_all_lists_overlapping_matches_with_shown_row_numbers() {
    let (mut host, mut fr, mut window) = setup_find();
    let tl_idx = host.add(
        "[Script Info]\nTLMode: Yes\nTLMode Style: TLmode\n\n[V4+ Styles]\nFormat: Name\nStyle: \
         Default\nStyle: TLmode\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
         MarginV, Effect, Text\n\
         Comment: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,aaa orig\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated aa\n",
        "tl.ass",
    );
    assert_eq!(host.session_at(tl_idx).document().lines().count(), 1);
    host.edit_line(0, 1, |l| l.visibility = LineVisibility::Hidden);
    window.find = b"aa".to_vec();
    fr.find_in_all_opened(&mut host, &window);
    assert!(fr.results_shown());
    let r = fr.results();
    assert_eq!(r.len(), 4);
    assert!(r[0].header);
    assert_eq!(u16_str(&r[0].text), "tl.ass");
    assert_eq!(u16_str(&r[1].text), "aaa orig");
    assert_eq!(r[1].start, 0);
    assert_eq!(r[2].start, 1);
    assert!(!r[2].translation);
    assert_eq!(u16_str(&r[3].text), "translated aa");
    assert!(r[3].translation);
    assert_eq!(r[3].start, 11);
    assert_eq!(r[3].id_line, 1);

    window.find = b"hello".to_vec();
    host.target = 0;
    fr.find_all_in_current(&mut host, &window);
    let lines: Vec<(usize, usize)> = fr
        .results()
        .iter()
        .filter(|x| !x.header)
        .map(|x| (x.key_line, x.id_line))
        .collect();
    assert_eq!(lines, vec![(0, 1), (0, 1), (2, 2), (3, 3)]);
    window.field = FindField::Actor;
    window.find = b"bo".to_vec();
    fr.find_all_in_current(&mut host, &window);
    assert_eq!(fr.results().len(), 2);
    assert_eq!(u16_str(&fr.results()[1].text), "Bob  ->  {\\i1}hello{\\b1}");
}

// parity: Find.FindAllEndOfTextRecordsALineOnce
#[test]
fn find_all_end_of_text_records_a_line_once() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    window.match_at = FindMatchAt::End;
    fr.find_all_in_current(&mut host, &window);
    assert_eq!(fr.results().len(), 3);
    assert_eq!(fr.results()[1].key_line, 0);
    assert_eq!(fr.results()[2].key_line, 3);
}

// parity: Find.ResultsChecksAndGroups
#[test]
fn results_checks_and_groups() {
    let (mut host, mut fr, mut window) = setup_find();
    host.add(
        &format!("{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,hello\n"),
        "b.ass",
    );
    window.find = b"hello".to_vec();
    fr.find_in_all_opened(&mut host, &window);
    assert_eq!(fr.results().len(), 7);
    assert!(fr.results()[5].header);
    fr.toggle_checked(0);
    for i in 0..5 {
        assert!(!fr.results()[i].checked);
    }
    assert!(fr.results()[6].checked);
    fr.toggle_checked(2);
    assert!(fr.results()[0].checked);
    fr.toggle_checked(2);
    assert!(!fr.results()[0].checked);
    fr.toggle_group(0);
    assert!(!fr.results()[1].visible);
    assert!(fr.results()[6].visible);
    fr.toggle_group(0);
    assert!(fr.results()[1].visible);
    fr.check_all(true);
    assert!(fr.results()[0].checked && fr.results()[3].checked);
    host.target = 1;
    fr.show_result(&mut host, 4);
    assert_eq!(host.target, 0);
    assert_eq!(host.last_match(0), (3, 1, 8, 13));
}

// parity: Find.ReplaceCheckedAppliesTheCheckedMatchesAsOneStepPerDocument
#[test]
fn replace_checked_applies_the_checked_matches_as_one_step_per_document() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"hello".to_vec();
    window.include_comments = true;
    fr.find_all_in_current(&mut host, &window);
    assert_eq!(fr.results().len(), 6);
    fr.toggle_checked(2);
    host.edit_line(0, 3, |l| l.text = b"changed hello".to_vec());
    fr.replace_checked(&mut host, b"Bye!");
    assert!(!fr.can_replace_checked());
    assert_eq!(
        host.texts(0),
        vec![
            "Bye! hello",
            "Bye! sign",
            "{\\i1}Bye!{\\b1}",
            "changed hello"
        ]
    );
    assert_eq!(
        s(&host.session_at(0).history_steps().last().unwrap().name),
        "Replace all"
    );
    assert_eq!(host.session_at(0).history_size(), 3);
    assert_eq!(host.logs.len(), 1);
    assert_eq!(
        host.logs[0],
        "Line 4 cannot be replaced,\nbecause it was edited."
    );
    host.session_at_mut(0).undo();
    window.find = b"l".to_vec();
    fr.find_all_in_current(&mut host, &window);
    fr.replace_checked(&mut host, b"LL");
    assert_eq!(host.texts(0)[0], "HeLLLLo heLLLLo");
}

// parity: Find.ReplaceCheckedEditsOnlyTheLinesItChanged
#[test]
fn replace_checked_edits_only_the_lines_it_changed() {
    let (mut host, mut fr, mut window) = setup_find();
    let text = format!(
        "{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,abc\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,z\n"
    );
    host.docs.clear();
    host.add(&text, "a.ass");
    window.find = b"b(?=c)|z".to_vec();
    window.regex = true;
    fr.find_all_in_current(&mut host, &window);
    assert_eq!(fr.results().len(), 3);
    fr.replace_checked(&mut host, b"Y");
    assert_eq!(host.texts(0), vec!["abc", "Y"]);
    let lines: Vec<_> = host.session_at(0).document().lines().collect();
    assert!(!lines[0].edited);
    assert!(lines[1].edited);
    assert_eq!(
        s(&host.session_at(0).history_steps().last().unwrap().name),
        "Replace all"
    );
}

// parity: Find.ReplaceCheckedOnlyReplacesTextResults
#[test]
fn replace_checked_only_replaces_text_results() {
    let (mut host, mut fr, mut window) = setup_find();
    window.find = b"Anna".to_vec();
    window.field = FindField::Actor;
    fr.find_all_in_current(&mut host, &window);
    assert_eq!(fr.results().len(), 2);
    fr.replace_checked(&mut host, b"X");
    assert_eq!(host.session_at(0).history_size(), 1);
    assert_eq!(host.logs.len(), 1);
}

// parity: Files.FindInFilesListsMatchesPerFile
#[test]
fn find_in_files_lists_matches_per_file() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    assert!(fr.results_shown());
    let rows: Vec<String> = fr
        .results()
        .iter()
        .map(|r| {
            if r.header {
                format!("# {}", u16_str(&r.text))
            } else {
                format!("{}:{}", r.id_line, u16_str(&r.text))
            }
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            "# /subs/a.ass",
            "1:Hello cat",
            "# /subs/b.srt",
            "1:first cat\\Nsecond",
            "# /subs/c.txt",
            "1:plain cat line"
        ]
    );
    assert_eq!(fr.results()[1].path, b"/subs/a.ass");
    assert!(host.writes.is_empty());
    assert_eq!(s(&fr.recent().paths[0]), "/subs");
    host.folder_valid = false;
    fr.find_in_files(&mut host, &window);
    assert_eq!(
        s(&host.questions.last().unwrap().text),
        "Search path is invalid"
    );
}

// parity: Files.ReplaceInFilesWritesOnlyChangedTargetsAfterABackup
#[test]
fn replace_in_files_writes_only_changed_targets_after_a_backup() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"cat".to_vec();
    window.replace = b"dog".to_vec();
    window.replace_shown = false;
    fr.replace_in_files(&mut host, &window);
    assert!(host.questions.is_empty());
    window.replace_shown = true;
    host.answers = VecDeque::from([FindAnswer::No]);
    fr.replace_in_files(&mut host, &window);
    assert!(host.writes.is_empty());
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 3 times.");
    let written: Vec<String> = host.writes.iter().map(|(p, _)| s(p)).collect();
    assert_eq!(written, vec!["/subs/a.ass", "/subs/b.srt", "/subs/c.txt"]);
    assert_eq!(
        host.backups,
        vec![
            b"/subs/a.ass".to_vec(),
            b"/subs/b.srt".to_vec(),
            b"/subs/c.txt".to_vec()
        ]
    );
    assert_eq!(
        u16_str(&host.writes[0].1),
        "[Script Info]\r\nTitle: x\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
         MarginV, Effect, Text\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello dog\r\n\
         Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,a cat comment\r\n\r\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,no match\r\n"
    );
    assert_eq!(
        u16_str(&host.writes[1].1),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\nfirst dog\r\nsecond\r\n\r\n\
         2\r\n00:00:03,000 --> 00:00:04,000\r\nnothing\r\n\r\n"
    );
    assert_eq!(
        u16_str(&host.writes[2].1),
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,plain dog line\r\nother\r\n"
    );
    host.files.insert(
        b"/subs/a.ass".to_vec(),
        u16_vec("[Events]\nComment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,a cat comment\n"),
    );
    host.writes.clear();
    window.include_comments = true;
    window.filters = b"*.ass".to_vec();
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert_eq!(host.writes.len(), 1);
    assert_eq!(
        u16_str(&host.writes[0].1),
        "[Events]\r\nComment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,a dog comment\r\n"
    );
}

// parity: Files.RegexMatchErrorsAreLoggedAsNoMatch
#[test]
fn files_regex_match_errors_are_logged_as_no_match() {
    let (mut host, mut fr, mut window) = setup_files();
    host.files.insert(
        b"/subs/long.ass".to_vec(),
        u16_vec(&format!(
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{}b\n",
            "a".repeat(40)
        )),
    );
    host.listed = vec![b"/subs/long.ass".to_vec()];
    window.find = b"(a+)+$".to_vec();
    window.regex = true;
    fr.find_in_files(&mut host, &window);
    assert!(fr.results().is_empty());
    assert_eq!(host.logs.len(), 1);
    assert!(
        host.logs[0].starts_with("Failed to find match for regular expression: "),
        "{}",
        host.logs[0]
    );
    host.logs.clear();
    window.replace = b"x".to_vec();
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert!(host.writes.is_empty());
    assert_eq!(host.logs.len(), 1);
    assert!(
        host.logs[0].starts_with("Failed to find match for regular expression: "),
        "{}",
        host.logs[0]
    );
}

// parity: Files.OtherFieldsSearchOnlyAssFiles
#[test]
fn other_fields_search_only_ass_files() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"Default".to_vec();
    window.field = FindField::Style;
    fr.find_in_files(&mut host, &window);
    let headers: Vec<String> = fr
        .results()
        .iter()
        .filter(|r| r.header)
        .map(|r| u16_str(&r.text))
        .collect();
    assert_eq!(headers, vec!["/subs/a.ass", "/subs/d.ass"]);
}

// parity: Files.ReplaceCheckedInFilesRewritesTheCheckedLines
#[test]
fn replace_checked_in_files_rewrites_the_checked_lines() {
    let (mut host, mut fr, mut window) = setup_files();
    host.files.insert(
        b"/subs/e.ass".to_vec(),
        u16_vec(
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,cat one\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cat two\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,three\n",
        ),
    );
    host.listed = vec![b"/subs/e.ass".to_vec(), b"/subs/c.txt".to_vec()];
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    assert_eq!(fr.results().len(), 5);
    fr.toggle_checked(4);
    fr.toggle_checked(2);
    fr.replace_checked(&mut host, b"dog");
    assert_eq!(host.writes.len(), 1);
    assert_eq!(
        u16_str(&host.writes[0].1),
        "[Events]\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,dog one\r\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cat two\r\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,three\r\n"
    );
}

// parity: Files.ReplaceCheckedInFilesKeepsAnEditedLineAndTheRest
#[test]
fn replace_checked_in_files_keeps_an_edited_line_and_the_rest() {
    let (mut host, mut fr, mut window) = setup_files();
    host.files.insert(
        b"/subs/e.ass".to_vec(),
        u16_vec(
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,cat one\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cat two\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,three cat\n",
        ),
    );
    host.listed = vec![b"/subs/e.ass".to_vec()];
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    assert_eq!(fr.results().len(), 4);
    host.files.insert(
        b"/subs/e.ass".to_vec(),
        u16_vec(
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,cat one\n\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cat 2  \n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,three cat\n",
        ),
    );
    fr.replace_checked(&mut host, b"dog");
    assert_eq!(host.writes.len(), 1);
    assert_eq!(
        u16_str(&host.writes[0].1),
        "[Events]\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,dog one\r\n\r\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cat 2  \r\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,three dog\r\n"
    );
    assert_eq!(host.logs.len(), 1);
    assert_eq!(
        host.logs[0],
        "Line 2 cannot be replaced,\nbecause it was edited."
    );
}

// parity: Files.AFileThatCannotBeWrittenIsStillCountedAsLegacyCountedIt
#[test]
fn a_file_that_cannot_be_written_is_still_counted_as_legacy_counted_it() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"cat".to_vec();
    window.replace = b"dog".to_vec();
    host.unwritable.insert(b"/subs/a.ass".to_vec());
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().text), "Replaced 3 times.");
    assert_eq!(
        host.questions.last().unwrap().info,
        FindQuestionInfo::Replaced
    );
    assert_eq!(s(&host.questions.last().unwrap().argument), "3");
    assert_eq!(host.writes.len(), 2);
}

// parity: Files.TheTotalIsTheSumOfEachFilesReplacements
#[test]
fn the_total_is_the_sum_of_each_files_replacements() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"cat".to_vec();
    window.replace = b"dog".to_vec();
    host.listed = vec![
        b"/subs/a.ass".to_vec(),
        b"/subs/d.ass".to_vec(),
        b"/subs/b.srt".to_vec(),
        b"/subs/c.txt".to_vec(),
        b"/subs/e.txt".to_vec(),
        b"/subs/f.txt".to_vec(),
    ];
    host.files.insert(
        b"/subs/a.ass".to_vec(),
        u16_vec("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,cat\n"),
    );
    host.files.insert(
        b"/subs/d.ass".to_vec(),
        u16_vec("[Script Info]\nTitle: no events, cat\n"),
    );
    host.files.insert(
        b"/subs/b.srt".to_vec(),
        u16_vec("1\n00:00:01,000 --> 00:00:02,000\ncat\n\n2\n00:00:03,000 --> 00:00:04,000\ncat\n"),
    );
    host.files
        .insert(b"/subs/c.txt".to_vec(), u16_vec("cat\ncat\ncat\n"));
    host.files.insert(b"/subs/e.txt".to_vec(), u16_vec("cat\n"));
    host.files
        .insert(b"/subs/f.txt".to_vec(), u16_vec("no match\n"));
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert_eq!(s(&host.questions.last().unwrap().argument), "7");
    let written: Vec<String> = host.writes.iter().map(|(p, _)| s(p)).collect();
    assert_eq!(
        written,
        vec!["/subs/a.ass", "/subs/b.srt", "/subs/c.txt", "/subs/e.txt"]
    );
    assert_eq!(host.backups.len(), 4);
}

// parity: Files.LinuxCrlfAssFilesCountTheirBlankLinesAndKeepEveryLineEnd
#[test]
fn linux_crlf_ass_files_count_their_blank_lines_and_keep_every_line_end() {
    let (mut host, mut fr, mut window) = setup_files();
    host.files.insert(
        b"/subs/a.ass".to_vec(),
        u16_vec(
            "[Script Info]\r\nTitle: x\r\n\r\n[Events]\r\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\r\n\r\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,cat  \r\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,last \r\n",
        ),
    );
    host.listed = vec![b"/subs/a.ass".to_vec()];
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    assert_eq!(fr.results().len(), 2);
    assert_eq!(fr.results()[1].id_line, 3);
    assert_eq!(fr.results()[1].key_line, 2);
    assert_eq!(u16_str(&fr.results()[1].text), "cat");
    window.replace = b"dog".to_vec();
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert_eq!(host.writes.len(), 1);
    assert_eq!(
        u16_str(&host.writes[0].1),
        "[Script Info]\r\nTitle: x\r\n\r\n[Events]\r\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\r\n\r\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,dog\r\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,last \r\n"
    );
}

// parity: Files.LinuxCrlfSrtFilesAreOneCueAsLegacyReadThem
#[test]
fn linux_crlf_srt_files_are_one_cue_as_legacy_read_them() {
    let (mut host, mut fr, mut window) = setup_files();
    host.files.insert(
        b"/subs/b.srt".to_vec(),
        u16_vec(
            "1\r\n00:00:01,000 --> 00:00:02,000\r\nfirst\r\n\r\n2\r\n\
             00:00:03,000 --> 00:00:04,000\r\ncat\r\n",
        ),
    );
    host.listed = vec![b"/subs/b.srt".to_vec()];
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    assert_eq!(fr.results().len(), 2);
    assert_eq!(fr.results()[1].id_line, 1);
    assert_eq!(
        u16_str(&fr.results()[1].text),
        "first\\N\\N2\\N00:00:03,000 --> 00:00:04,000\\Ncat"
    );
    window.replace = b"dog".to_vec();
    host.answers = VecDeque::from([FindAnswer::Yes]);
    fr.replace_in_files(&mut host, &window);
    assert_eq!(host.writes.len(), 1);
    assert_eq!(
        u16_str(&host.writes[0].1),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\nfirst\r\n\r\n2\r\n\
         00:00:03,000 --> 00:00:04,000\r\ndog\r\n\r\n"
    );
}

// parity: Files.ShowingAFileResultWaitsForItsOpen
#[test]
fn showing_a_file_result_waits_for_its_open() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    assert_eq!(s(&fr.results()[1].path), "/subs/a.ass");
    host.hold_open = true;
    fr.show_result(&mut host, 1);
    assert_eq!(host.opened, vec![b"/subs/a.ass".to_vec()]);
    assert!(fr.busy());
    fr.find_in_files(&mut host, &window);
    fr.show_result(&mut host, 1);
    assert_eq!(host.opened.len(), 1);
    let idx = host.add(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello cat\n",
        "a.ass",
    );
    let opened_id = host.docs[idx].id;
    let first_line_id = host.row(idx, 0);
    fr.complete_open_file(&mut host, Some(opened_id));
    assert!(!fr.busy());
    assert_eq!(host.shown.len(), 1);
    assert_eq!(host.shown[0].document, opened_id);
    assert_eq!(host.shown[0].line, first_line_id);
    assert_eq!(host.shown[0].start, 6);
    assert_eq!(host.shown[0].end, 9);
    host.hold_open = false;
    host.open_answer = None;
    fr.show_result(&mut host, 1);
    assert_eq!(host.shown.len(), 1);
    assert!(!fr.busy());
}

// parity: Files.ResultsFromTabsAfterAFilesSearchAreNotReplaced
#[test]
fn results_from_tabs_after_a_files_search_are_not_replaced() {
    let (mut host, mut fr, mut window) = setup_files();
    window.find = b"cat".to_vec();
    fr.find_in_files(&mut host, &window);
    let tabs = FindReplaceSettings {
        find: b"hello".to_vec(),
        ..FindReplaceSettings::default()
    };
    fr.find_all_in_current(&mut host, &tabs);
    fr.replace_checked(&mut host, b"X");
    assert_eq!(host.texts(0)[0], "Hello hello");
    assert!(host.writes.is_empty());
}

// parity: FindReplaceRecent.AddRecentPerTabAndTwentyWhenLoaded
#[test]
fn add_recent_per_tab_and_twenty_when_loaded() {
    let mut fr = FindReplace::new(TestRegexEngine::arc(), None);
    let mut recent = FindRecent::default();
    for i in 0..25u8 {
        recent.finds.push(vec![b'a' + i]);
    }
    fr.set_recent(recent);
    assert_eq!(fr.recent().finds.len(), 20);
}

struct CaptureBox {
    question: FindQuestion,
    expects_answer: bool,
    title: String,
}

struct CaptureHost {
    session: DocumentSession,
    id: DocumentId,
    boxes: Vec<CaptureBox>,
    editor: Option<(usize, usize)>,
}

impl FindReplaceHost for CaptureHost {
    fn current_id(&self) -> Option<DocumentId> {
        Some(self.id)
    }

    fn tab_ids(&self) -> Vec<DocumentId> {
        vec![self.id]
    }

    fn tab_name(&self, _id: DocumentId) -> Option<Vec<u8>> {
        Some(b"capture.ass".to_vec())
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        (id == self.id).then_some(&self.session)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        (id == self.id).then_some(&mut self.session)
    }

    fn ask(&mut self, question: FindQuestion, expects_answer: bool) -> Option<FindAnswer> {
        let title = s(&question.title);
        self.boxes.push(CaptureBox {
            question,
            expects_answer,
            title,
        });
        self.editor = None;
        None
    }

    fn log_line(&mut self, line: FindLog) {
        let error = matches!(
            line.kind,
            FindLogKind::InvalidRegex | FindLogKind::MatchError
        );
        self.boxes.push(CaptureBox {
            question: FindQuestion::default(),
            expects_answer: false,
            title: if error {
                "Hikarisub Error".to_owned()
            } else {
                "Log window".to_owned()
            },
        });
    }

    fn show_line(
        &mut self,
        _document: DocumentId,
        line: LineId,
        keep_selection: bool,
        role: i32,
        start: usize,
        end: usize,
    ) {
        let mut sel = self.session.selection().clone();
        if !keep_selection {
            sel.selected.clear();
            sel.selected.insert(line);
        }
        sel.active = Some(line);
        self.session.set_selection(sel);
        if role == 1 {
            self.editor = Some((start, end));
        } else {
            self.editor = None;
        }
    }

    fn list_files(
        &mut self,
        _folder: &[u8],
        _filter: &[u8],
        _subfolders: bool,
        _hidden: bool,
    ) -> Option<Vec<Vec<u8>>> {
        None
    }

    fn read_file(&mut self, _path: &[u8]) -> Option<Vec<u16>> {
        None
    }

    fn file_exists(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn backup_file(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn write_file(&mut self, _path: &[u8], _text: &[u16]) -> bool {
        false
    }

    fn open_file(&mut self, _path: &[u8]) -> Option<Option<DocumentId>> {
        Some(None)
    }
}

fn capture_dump(host: &CaptureHost) -> Value {
    let doc = host.session.document();
    let tl = doc.script_info(b"TLMode").unwrap_or_default() == b"Yes";
    let mut texts = Vec::new();
    let mut rows = BTreeMap::new();
    for (i, line) in doc.lines().enumerate() {
        rows.insert(line.id, i as i64);
        let text = if tl && !line.translation.is_empty() {
            s(&line.translation)
        } else {
            s(&line.text)
        };
        texts.push(Value::String(text));
    }
    let mut sel_rows: Vec<i64> = host
        .session
        .selection()
        .selected
        .iter()
        .map(|id| *rows.get(id).unwrap())
        .collect();
    sel_rows.sort_unstable();
    let active = host
        .session
        .selection()
        .active
        .map_or(-1, |id| *rows.get(&id).unwrap());
    let (ed_start, ed_end) = host.editor.unwrap_or((0, 0));
    json!({
        "texts": texts,
        "selected": sel_rows,
        "active": active,
        "editor_selection": [ed_start as i64 + 1, ed_end as i64 + 1],
    })
}

fn legacy_dump(state: &Value) -> Value {
    let texts: Vec<Value> = state["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].clone())
        .collect();
    json!({
        "texts": texts,
        "selected": state["selected"],
        "active": state["active"],
        "editor_selection": state["editor_selection"],
    })
}

// parity: FindReplaceCapture.ReplaysTheLegacyCaptures
#[test]
fn replays_the_legacy_captures() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let plan: Value = serde_json::from_str(
        &std::fs::read_to_string(repo_root.join("tests/fixtures/legacy-cases/plan.json")).unwrap(),
    )
    .unwrap();
    let observed: Value = serde_json::from_str(
        &std::fs::read_to_string(
            repo_root.join("tests/fixtures/legacy-observations/run-37216509697/observations.json"),
        )
        .unwrap(),
    )
    .unwrap();

    let mut legacy = BTreeMap::new();
    for c in observed["cases"].as_array().into_iter().flatten() {
        for o in c["observations"].as_array().into_iter().flatten() {
            if let Some(id) = o["id"].as_str() {
                legacy.insert(id.to_owned(), o.clone());
            }
        }
    }

    let departures: BTreeSet<&str> = BTreeSet::from([
        "F1-replace-next-stale",
        "F1-find-all-end-of-text",
        "F1-replace-all-empty-match",
        "F1-next-text",
        "F1-wrap-from-selected",
        "F1-beginning-of-text",
        "F1-beginning-of-text-regex",
        "F1-end-of-text",
        "F1-replace-next",
    ]);

    let mut compared = 0usize;
    for c in plan["ui"]["cases"].as_array().unwrap() {
        if c["card"].as_str() != Some("F1") {
            continue;
        }
        let id = c["id"].as_str().unwrap();
        let legacy_case = legacy
            .get(id)
            .unwrap_or_else(|| panic!("no legacy capture for {id}"));
        let legacy_steps = legacy_case["steps"].as_array().unwrap();

        let input_path = repo_root
            .join("tests/fixtures/legacy-cases/inputs")
            .join(c["inputs"][0].as_str().unwrap());
        let input_bytes = std::fs::read(&input_path).unwrap();
        let mut session = DocumentSession::new(
            SubtitleDocument::new(load_ass(&input_bytes).document),
            false,
        );
        let first_id = session.document().lines().next().unwrap().id;
        session.set_selection(Selection {
            active: Some(first_id),
            selected: BTreeSet::from([first_id]),
            anchor: Some(first_id),
            extent: None,
        });
        let mut host = CaptureHost {
            session,
            id: DocumentId(1),
            boxes: Vec::new(),
            editor: None,
        };
        let mut fr = FindReplace::new(TestRegexEngine::arc(), None);
        let config = &c["config"];
        let options = config["FIND_REPLACE_OPTIONS"].as_i64().unwrap_or(0) as i32;
        let mut window = find_replace_from_options(options);
        if let Some(styles) = config["FIND_REPLACE_STYLES"].as_str() {
            window.styles = styles.as_bytes().to_vec();
        }

        let plan_steps = c["steps"].as_array().unwrap();
        for (i, step) in plan_steps.iter().enumerate() {
            let d = step["do"].as_str().unwrap();
            match d {
                "select" => {
                    let all: Vec<LineId> = host.session.document().lines().map(|l| l.id).collect();
                    let rows = step["rows"].as_array().unwrap();
                    let mut selected = BTreeSet::new();
                    for r in rows {
                        selected.insert(all[r.as_u64().unwrap() as usize]);
                    }
                    let last = all[rows.last().unwrap().as_u64().unwrap() as usize];
                    host.session.set_selection(Selection {
                        active: Some(last),
                        selected,
                        anchor: Some(last),
                        extent: None,
                    });
                    host.editor = None;
                }
                "open" => {
                    window.replace_shown = step["tab"].as_str() != Some("find");
                }
                "find_text" => {
                    window.find = step["text"].as_str().unwrap_or("").as_bytes().to_vec();
                }
                "replace_text" => {
                    window.replace = step["text"].as_str().unwrap_or("").as_bytes().to_vec();
                }
                "find" => {
                    fr.find(&mut host, &window);
                }
                "replace_next" => {
                    fr.replace(&mut host, &window);
                }
                "replace_all" => {
                    fr.replace_all(&mut host, &window);
                }
                "find_all_current" => {
                    fr.find_all_in_current(&mut host, &window);
                }
                "results_replace" => {
                    fr.replace_checked(&mut host, step["text"].as_str().unwrap_or("").as_bytes());
                }
                "answer" => {
                    if let Some(bx) = host.boxes.pop() {
                        let ans_str = step["answer"].as_str().unwrap_or("");
                        let yes = ans_str == "yes" || ans_str == "ok";
                        let a = match bx.question.kind {
                            FindQuestionKind::ConfirmFiles => {
                                if yes {
                                    FindAnswer::Yes
                                } else {
                                    FindAnswer::No
                                }
                            }
                            FindQuestionKind::Styles => {
                                if yes {
                                    FindAnswer::Ok
                                } else {
                                    FindAnswer::Cancel
                                }
                            }
                            FindQuestionKind::NoStyles => {
                                if yes {
                                    FindAnswer::Yes
                                } else {
                                    FindAnswer::Cancel
                                }
                            }
                            FindQuestionKind::Message => FindAnswer::Ok,
                        };
                        if bx.expects_answer {
                            fr.answer(&mut host, a);
                        }
                        let expected_title = legacy_steps[i]["title"].as_str().unwrap_or("");
                        assert_eq!(bx.title, expected_title, "{id} step {i}");
                    }
                }
                "dump" => {
                    let mine = capture_dump(&host);
                    let l = &legacy_steps[i];
                    if !l["state"].is_object() {
                        assert!(
                            departures.contains(id),
                            "{id} step {i}: legacy did not answer"
                        );
                    } else {
                        let theirs = legacy_dump(&l["state"]);
                        compared += 1;
                        if mine != theirs {
                            assert!(
                                departures.contains(id),
                                "{id} step {i}:\n  HikariSub: {mine}\n  legacy:    {theirs}"
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
    assert!(compared > 50, "compared={compared}");
}
