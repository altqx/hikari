mod common;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use common::TestRegexEngine;
use hikari_ass::load_ass;
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::LineId;
use hikari_tools::{
    FileWrite, FindAnswer, FindField, FindInText, FindLines, FindLog, FindMatchAt, FindQuestion,
    FindQuestionInfo, FindQuestionKind, FindReplace, FindReplaceHost, FindReplaceSettings,
    FindScope, find_replace_from_options,
};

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
    not_copied: BTreeSet<Vec<u8>>,
    damaged_by_rewriting: BTreeSet<Vec<u8>>,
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
            not_copied: BTreeSet::new(),
            damaged_by_rewriting: BTreeSet::new(),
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

    fn row(&self, doc_idx: usize, row_idx: usize) -> LineId {
        self.docs[doc_idx]
            .session
            .document()
            .lines()
            .nth(row_idx)
            .unwrap()
            .id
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
        if self.not_copied.contains(path) {
            return false;
        }
        self.backups.push(path.to_vec());
        true
    }

    fn write_file(&mut self, path: &[u8], text: &[u16]) -> FileWrite {
        if self.unwritable.contains(path) {
            return FileWrite::Failed;
        }
        self.writes.push((path.to_vec(), text.to_vec()));
        self.files.insert(path.to_vec(), text.to_vec());
        FileWrite::Written
    }

    fn rewriting_damages(&mut self, path: &[u8]) -> bool {
        self.damaged_by_rewriting.contains(path)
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
    let fr = FindReplace::new(TestRegexEngine::arc());
    let window = FindReplaceSettings {
        replace_shown: false,
        ..FindReplaceSettings::default()
    };
    (host, fr, window)
}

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
    assert_eq!(fr.count(&mut host, &window).lines.len(), 3);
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

#[test]
fn replace_in_files_changes_only_files_with_a_backup() {
    let (mut host, mut fr, mut window) = setup_find();
    let line =
        |text| format!("[Events]\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\r\n");
    let [first, second, third, damaged, unreadable] = [
        b"/subs/a.ass",
        b"/subs/b.ass",
        b"/subs/c.ass",
        b"/subs/d.ass",
        b"/subs/e.ass",
    ]
    .map(|p| p.to_vec());
    for path in [&first, &second, &third, &damaged] {
        let text = line("cat").encode_utf16().collect();
        host.files.insert(path.clone(), text);
        host.listed.push(path.clone());
    }
    host.listed.push(unreadable.clone());
    host.damaged_by_rewriting = BTreeSet::from([damaged, unreadable]);
    host.not_copied.insert(second.clone());
    host.unwritable.insert(third.clone());
    host.answers = VecDeque::from([FindAnswer::Yes]);
    window.folder = b"/subs".to_vec();
    window.find = b"cat".to_vec();
    window.replace = b"dog".to_vec();
    window.replace_shown = true;

    fr.replace_in_files(&mut host, &window);

    let dog = line("dog").encode_utf16().collect();
    assert_eq!(host.backups, [first.clone(), third]);
    assert_eq!(host.writes, [(first, dog)]);
    assert_eq!(
        host.logs,
        [
            "Cannot back up /subs/b.ass.",
            "Cannot write /subs/c.ass.",
            "Cannot keep every byte of /subs/d.ass.",
            "Cannot keep every byte of /subs/e.ass.",
        ]
    );
    let replaced = host.questions.last().expect("result");
    assert_eq!(s(&replaced.argument), "1");
}

#[test]
fn replacing_in_a_text_file_changes_only_the_found_text() {
    let path = b"/subs/a.txt".to_vec();
    let text = |word| {
        format!(
            "  {word}, {word}  \r\n\r\n{{10}}{{20}}a {word} \t\nnothing \r\n\n;{word}\nold\rmac {word}\r\nlast {word}"
        )
        .encode_utf16()
        .collect::<Vec<u16>>()
    };
    let (mut host, mut fr, mut window) = setup_find();
    host.files.insert(path.clone(), text("cat"));
    host.listed.push(path.clone());
    host.answers = VecDeque::from([FindAnswer::Yes]);
    window.folder = b"/subs".to_vec();
    window.find = b"cat".to_vec();
    window.replace = b"horse".to_vec();
    window.replace_shown = true;
    window.include_comments = true;

    fr.replace_in_files(&mut host, &window);
    assert_eq!(host.files[&path], text("horse"));

    window.find = b"horse".to_vec();
    fr.find_in_files(&mut host, &window);
    fr.replace_checked(&mut host, b"ox");
    assert_eq!(host.files[&path], text("ox"));
}
