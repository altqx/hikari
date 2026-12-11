use hikari_ass::load_ass;
use hikari_hunspell::{HunspellBackend, hunspell_spelling_loader};
use hikari_spelling::{
    SpellChecker, SpellMarkKind, SpellStatus, SpellingBackend, check_text, editor_marks,
    legacy_spelling_text,
};
use hikari_subtitle::SubtitleFormat;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn spelling_fixtures() -> PathBuf {
    repo_root().join("tests/fixtures/spelling")
}

fn capture_inputs() -> PathBuf {
    repo_root().join("tests/fixtures/legacy-cases/inputs")
}

fn load(name: &str) -> Box<dyn SpellingBackend> {
    let dir = spelling_fixtures();
    let aff = dir.join(format!("{name}.aff"));
    let dic = dir.join(format!("{name}.dic"));
    hunspell_spelling_loader()(&aff, &dic).expect("hunspell backend loads")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-hunspell-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// parity: HunspellSpelling.ChecksSuggestsAndAddsWords
#[test]
fn checks_suggests_and_adds_words() {
    let mut backend = load("en_TEST");
    assert!(backend.spell("Hello"));
    assert!(backend.spell("worlds"));
    assert!(backend.spell("don't"));
    assert!(!backend.spell("wrold"));
    assert!(!backend.spell(""));
    assert!(backend.suggest("wrold").iter().any(|w| w == "world"));
    assert!(backend.suggest("Teh").iter().any(|w| w == "The"));
    assert!(!backend.spell("bad\0word"));
    assert!(backend.suggest("bad\0word").is_empty());
    backend.add("Hikari");
    assert!(backend.spell("Hikari"));
    assert!(backend.remove("Hikari"));
    assert!(!backend.spell("Hikari"));
    backend.add("bad\0word");
}

// parity: HunspellSpelling.ConvertsToTheDictionaryEncoding
#[test]
fn converts_to_the_dictionary_encoding() {
    let mut backend = load("pl_TEST");
    assert!(backend.spell("gęś"));
    assert!(!backend.spell("gęsi"));
    assert!(!backend.spell("日本"));
    assert!(backend.suggest("gęź").iter().any(|w| w == "gęś"));
    backend.add("źdźbło");
    assert!(backend.spell("źdźbło"));
}

// parity: HunspellSpelling.MissingFilesCheckNothingAsCorrect
#[test]
fn missing_files_check_nothing_as_correct() {
    let mut backend = load("missing");
    assert!(!backend.spell("Hello"));
}

// parity: HunspellSpelling.WindowsPathWithDotsOpens
#[test]
fn windows_path_with_dots_opens() {
    let dir = spelling_fixtures()
        .join("subdir-that-does-not-exist")
        .join("..");
    let raw_aff = dir.join("en_TEST.aff");
    let raw_dic = dir.join("en_TEST.dic");
    #[cfg(windows)]
    let (aff, dic) = (raw_aff, raw_dic);
    #[cfg(not(windows))]
    let (aff, dic) = (
        hikari_hunspell::normalize_lexical(&raw_aff),
        hikari_hunspell::normalize_lexical(&raw_dic),
    );
    let mut backend = HunspellBackend::open(&aff, &dic).expect("normalized path opens");
    assert!(backend.spell("Hello"));
}

// parity: HunspellSpelling.SpellCheckerInitializesFromTheFolder
#[test]
fn spell_checker_initializes_from_the_folder() {
    let user = TempDir::new("init");
    fs::write(user.0.join("UserDic.udic"), b"\xEF\xBB\xBFHikari\r\nwrold").unwrap();
    let mut checker = SpellChecker::new(
        vec![user.0.clone(), spelling_fixtures()],
        Some(hunspell_spelling_loader()),
    );
    assert_eq!(checker.initialize("en_TEST"), SpellStatus::Ready);
    assert!(checker.check_word("Hikari", false));
    assert!(checker.check_word("wrold", false));
    assert!(!checker.check_word("Teh", true));
    assert_eq!(checker.user_dictionary(), user.0.join("UserDic.udic"));
}

// parity: HunspellSpelling.MixedLinesMarkOnlyRealMisspellings
#[test]
fn mixed_lines_mark_only_real_misspellings() {
    let user = TempDir::new("mixed");
    let mut checker = SpellChecker::new(
        vec![user.0.clone(), spelling_fixtures()],
        Some(hunspell_spelling_loader()),
    );
    assert_eq!(checker.initialize("en_TEST"), SpellStatus::Ready);
    let spelling = legacy_spelling_text(false);
    let mut marked = |text: &str| -> Vec<String> {
        editor_marks(text, SubtitleFormat::Ass, &mut checker, &spelling, true)
            .marks
            .into_iter()
            .filter_map(|m| match m.kind {
                SpellMarkKind::Misspell(ms) => Some(ms.word),
                SpellMarkKind::Bracket => None,
            })
            .collect()
    };
    assert_eq!(
        marked("Hello world, 안녕하세요 세계!"),
        Vec::<String>::new()
    );
    assert_eq!(
        marked("Hello wrold, 안녕하세요 세게계!"),
        vec!["wrold", "세게계"]
    );
    assert_eq!(marked("The good kot, gęś"), Vec::<String>::new());
    assert_eq!(marked("The good kott, gęśi"), vec!["kott", "gęśi"]);
    assert_eq!(marked(r"{\i1}Hello{\i0} வணக்கம் உலகம்"), Vec::<String>::new());
    assert_eq!(marked("Hello வணக்கமம் உலகம் texts"), vec!["வணக்கமம்"]);
    assert_eq!(marked("привет こんにちは Teh"), vec!["Teh"]);
    assert!(
        checker
            .suggestions::<&str>("세게계", &[])
            .iter()
            .any(|w| w == "세계")
    );
    assert!(
        checker
            .suggestions("kott", &["The", "good", "kott"])
            .iter()
            .any(|w| w == "kot")
    );
}

fn char_offset(text: &str, byte_offset: usize) -> usize {
    text[..byte_offset].chars().count()
}

fn parse_srt_dialogue_lines(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    text.split("\n\n")
        .filter_map(|block| {
            let mut lines = block.lines();
            let _idx = lines.next()?;
            let _timing = lines.next()?;
            let body: Vec<&str> = lines.collect();
            if body.is_empty() {
                None
            } else {
                Some(body.join("\n"))
            }
        })
        .collect()
}

fn window_walk(input: &str, format: SubtitleFormat) -> Vec<(usize, usize, usize)> {
    let mut backend = load("en_TEST");
    let bytes = fs::read(capture_inputs().join(input)).unwrap();
    let lines: Vec<String> = if matches!(format, SubtitleFormat::Srt) {
        parse_srt_dialogue_lines(&bytes)
    } else {
        load_ass(&bytes)
            .document
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect()
    };
    let spelling = legacy_spelling_text(false);
    let mut out = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        for m in check_text(
            line,
            format,
            &spelling.segment,
            Some(|w: &str| backend.spell(w)),
        ) {
            let start = char_offset(line, m.range.start);
            let end = char_offset(line, m.range.end) - 1;
            out.push((row, start, end));
        }
    }
    out
}

// parity: LegacySpellingCapture.WindowWalkMatchesTheLinuxCapture
#[test]
fn window_walk_matches_the_linux_capture() {
    let legacy = vec![
        (0, 6, 10),
        (0, 16, 20),
        (1, 0, 8),
        (1, 10, 11),
        (2, 23, 25),
        (3, 6, 8),
        (3, 17, 18),
        (4, 0, 1),
        (4, 3, 5),
        (5, 6, 9),
        (5, 23, 27),
        (6, 0, 5),
        (6, 7, 8),
        (6, 10, 14),
        (7, 0, 0),
        (7, 2, 3),
        (7, 5, 5),
        (8, 0, 8),
        (8, 17, 19),
        (10, 12, 14),
        (10, 16, 20),
        (11, 0, 4),
        (11, 6, 12),
        (12, 0, 3),
        (12, 5, 11),
        (12, 14, 19),
        (12, 22, 27),
        (13, 26, 30),
        (13, 39, 42),
        (13, 44, 46),
        (15, 20, 28),
        (15, 30, 30),
        (15, 32, 35),
        (16, 14, 16),
        (17, 0, 2),
    ];
    assert_eq!(window_walk("spell-walk.ass", SubtitleFormat::Ass), legacy);
    assert_eq!(
        window_walk("spell-walk.srt", SubtitleFormat::Srt),
        vec![(0, 3, 5), (0, 12, 12), (0, 15, 19), (1, 6, 10)]
    );
}
