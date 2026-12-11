use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession, DraftChange, Selection, SubtitleDocument};
use hikari_spelling::fake::{FakeSpelling, FakeSpellingLog, ascii_spelling_text};
use hikari_spelling::{
    PluginDictionary, SharedSpellChecker, SpellCheckStatus, SpellCheckWalk, SpellChecker,
    SpellMarkKind, SpellMarks, SpellScratch, SpellStatus, SpellingBackendLoader, SpellingText,
    WalkOptions, WalkResult, WordTier, append_to_word_list, available_dictionaries,
    available_dictionaries_in_folders, editor_marks, line_words, read_user_dictionary,
    read_word_list, replace_in_editor, spells_translation,
};
use hikari_subtitle::{DocumentTime, LineId, LineVisibility, SharedLine, SubtitleFormat};
use hikari_task_pool::TaskPool;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const HEADER: &str =
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-spelling-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
}

fn select_only(session: &mut DocumentSession, id: LineId) {
    session.set_selection(Selection::single(id));
}

fn line_ids(session: &DocumentSession) -> Vec<LineId> {
    session.document().lines().map(|l| l.id).collect()
}

fn line_text_str(session: &DocumentSession, row: usize) -> String {
    let line = session.document().lines().nth(row).unwrap();
    String::from_utf8(line.text.clone()).unwrap()
}

fn line_translation_str(session: &DocumentSession, row: usize) -> String {
    let line = session.document().lines().nth(row).unwrap();
    String::from_utf8(line.translation.clone()).unwrap()
}

struct Fixture {
    dir: TempDir,
    log: Arc<Mutex<FakeSpellingLog>>,
    checker: SpellChecker,
    text: SpellingText,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = TempDir::new(tag);
        write_file(&dir.path.join("en_US.aff"), b"SET UTF-8\n");
        write_file(
            &dir.path.join("en_US.dic"),
            b"8\nHello\nworld/M\nthe\nThe\nis\ngood\ntext\nbig\n",
        );
        let log = Arc::new(Mutex::new(FakeSpellingLog::default()));
        let checker = SpellChecker::from_folder(
            dir.path.clone(),
            Some(FakeSpelling::loader(Some(Arc::clone(&log)))),
        );
        Self {
            dir,
            log,
            checker,
            text: ascii_spelling_text(),
        }
    }
}

// parity: Spelling.AvailableDictionariesPairByName
#[test]
fn available_dictionaries_pair_by_name() {
    let f = Fixture::new("pair");
    let folder = &f.dir.path;
    write_file(&folder.join("pl.dic"), b"1\nkot\n");
    write_file(&folder.join("pl.aff"), b"");
    write_file(&folder.join("readme.txt"), b"");
    fs::create_dir_all(folder.join("dir.dic")).unwrap();
    fs::create_dir_all(folder.join("dir.aff")).unwrap();

    #[cfg(not(windows))]
    {
        write_file(&folder.join(".hidden.dic"), b"1\nx\n");
        write_file(&folder.join(".hidden.aff"), b"");
        let mut listed = available_dictionaries(folder);
        assert!(!listed.iter().any(|s| s == ".hidden"));
        listed.sort();
        assert_eq!(listed, vec!["en_US", "pl"]);

        write_file(&folder.join("de.dic"), b"1\nHaus\n");
        write_file(&folder.join("ko_KR.aff"), b"");
        write_file(&folder.join("ta.dic"), b"1\nx\n");
        write_file(&folder.join("ta.aff"), b"");
        write_file(&folder.join("EN.DIC"), b"");
        write_file(&folder.join("EN.AFF"), b"");
        let mut sorted = available_dictionaries(folder);
        sorted.sort();
        assert_eq!(sorted, vec!["en_US", "pl", "ta"]);
    }

    assert!(available_dictionaries(&folder.join("missing")).is_empty());
}

// parity: Spelling.InitializeLoadsTheUserDictionary
#[test]
fn initialize_loads_the_user_dictionary() {
    let mut f = Fixture::new("init");
    write_file(
        &f.checker.user_dictionary(),
        b"\xEF\xBB\xBFkotek\r\n123\r\n\r\nzzz \r\n",
    );
    assert_eq!(f.checker.initialize("pl"), SpellStatus::NoDictionary);
    assert!(!f.checker.ready());
    assert!(f.checker.check_word("wrold", false));
    assert_eq!(f.checker.initialize(""), SpellStatus::Ready);
    assert_eq!(f.log.lock().unwrap().added, vec!["kotek", "zzz"]);
    assert!(f.checker.check_word("kotek", false));
    assert!(!f.checker.check_word("wrold", false));
    assert_eq!(
        f.checker
            .suggestions::<&str>("wrold", &[])
            .first()
            .map(String::as_str),
        Some("world")
    );
    let mut no_backend = SpellChecker::from_folder(f.dir.path.clone(), None);
    assert_eq!(no_backend.initialize("en_US"), SpellStatus::LoadFailed);
}

// parity: Spelling.UserWordsPersist
#[test]
fn user_words_persist() {
    let mut f = Fixture::new("persist");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    assert!(!f.checker.add_word("", WordTier::Mine));
    assert!(!f.checker.add_word("-12", WordTier::Mine));
    assert!(!f.checker.check_word("wrold", false));
    assert!(f.checker.add_word("wrold", WordTier::Mine));
    assert!(f.checker.check_word("wrold", false));
    assert!(f.checker.add_word("Gdańsk", WordTier::Mine));
    assert_eq!(
        read_bytes(&f.checker.user_dictionary()),
        b"\xEF\xBB\xBFwrold\nGda\xC5\x84sk"
    );
    assert_eq!(f.checker.added_words(), vec!["wrold", "Gdańsk"]);
    assert!(!f.checker.remove_words(&["nothing"]));
    assert!(f.checker.remove_words(&["wrold"]));
    assert_eq!(f.log.lock().unwrap().removed, vec!["wrold"]);
    assert!(!f.checker.check_word("wrold", false));
    assert_eq!(
        read_bytes(&f.checker.user_dictionary()),
        b"\xEF\xBB\xBFGda\xC5\x84sk\r\n"
    );
    assert!(f.checker.add_word("zzz", WordTier::Mine));
    #[cfg(windows)]
    assert_eq!(
        read_bytes(&f.checker.user_dictionary()),
        b"\xEF\xBB\xBFGda\xC5\x84sk\n\nzzz"
    );
    #[cfg(not(windows))]
    assert_eq!(
        read_bytes(&f.checker.user_dictionary()),
        b"\xEF\xBB\xBFGda\xC5\x84sk\r\n\nzzz"
    );
    assert!(f.checker.remove_words(&["Gdańsk", "zzz"]));
    assert_eq!(read_bytes(&f.checker.user_dictionary()), b"\xEF\xBB\xBF");
    assert_eq!(read_user_dictionary(&f.checker.user_dictionary()), None);
    assert!(f.checker.added_words().is_empty());
    assert!(f.checker.add_word("alpha", WordTier::Mine));
    assert_eq!(
        read_bytes(&f.checker.user_dictionary()),
        b"\xEF\xBB\xBFalpha"
    );
    write_file(&f.checker.user_dictionary(), b"");
    assert!(f.checker.add_word("beta", WordTier::Mine));
    assert_eq!(
        read_bytes(&f.checker.user_dictionary()),
        b"\xEF\xBB\xBFbeta"
    );
}

// parity: Spelling.UserWordsWithoutADictionary
#[test]
fn user_words_without_a_dictionary() {
    let mut f = Fixture::new("no-dict-user");
    assert!(!f.checker.add_word("wrold", WordTier::Mine));
    assert!(!f.checker.add_user_word(""));
    assert!(!f.checker.add_user_word("-12"));
    assert!(f.checker.add_user_word("wrold"));
    assert_eq!(f.checker.added_words(), vec!["wrold"]);
    assert!(f.checker.add_user_word("gone"));
    assert!(f.checker.remove_words(&["gone"]));
    assert_eq!(f.checker.added_words(), vec!["wrold"]);
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    assert!(f.checker.check_word("wrold", false));
    assert!(f.checker.add_user_word("zzyzx"));
    assert!(f.checker.check_word("zzyzx", false));
    assert_eq!(f.checker.added_words(), vec!["wrold", "zzyzx"]);
}

// parity: Spelling.ProjectWordsLoadBesideTheUsersAndAddToTheProjectFile
#[test]
fn project_words_load_beside_the_users_and_add_to_the_project_file() {
    let mut f = Fixture::new("proj");
    let project = f
        .dir
        .path
        .join("show")
        .join(".hikari")
        .join("dictionary.txt");
    write_file(&f.checker.user_dictionary(), b"\xEF\xBB\xBFkotek");
    write_file(&project, b"Haruhi\r\n  Kyon \n\nHaruhi\n");
    f.checker.set_project_words(project.clone());
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    assert!(f.checker.check_word("kotek", false));
    assert!(f.checker.check_word("Haruhi", false));
    assert!(f.checker.check_word("Kyon", false));
    assert!(!f.checker.check_word("Mikuru", false));

    assert!(!f.checker.add_word("-12", WordTier::Project));
    assert!(f.checker.add_word("Mikuru", WordTier::Project));
    assert!(f.checker.check_word("Mikuru", false));
    assert_eq!(read_bytes(&project), b"Haruhi\nKyon\nMikuru\n");
    assert_eq!(f.checker.added_words(), vec!["kotek"]);
    assert!(f.checker.add_project_word("Kyon"));
    assert_eq!(read_bytes(&project), b"Haruhi\nKyon\nMikuru\n");

    let mut without =
        SpellChecker::from_folder(f.dir.path.clone(), Some(FakeSpelling::loader(None)));
    assert!(!without.add_project_word("Mikuru"));
    assert_eq!(without.initialize("en_US"), SpellStatus::Ready);
    assert!(!without.check_word("Haruhi", false));
    assert!(!without.add_word("Itsuki", WordTier::Project));
}

// parity: Spelling.AProjectWordListIsMadeOnTheFirstAdd
#[test]
fn a_project_word_list_is_made_on_the_first_add() {
    let f = Fixture::new("proj-first");
    let list = f
        .dir
        .path
        .join("fresh")
        .join(".hikari")
        .join("dictionary.txt");
    assert!(read_word_list(&list).is_empty());
    assert!(append_to_word_list(&list, "Gdańsk"));
    assert_eq!(read_bytes(&list), b"Gda\xC5\x84sk\n");
    assert_eq!(read_word_list(&list), vec!["Gdańsk"]);
}

// parity: Spelling.TheWalkAddsToTheChosenTier
#[test]
fn the_walk_adds_to_the_chosen_tier() {
    let mut f = Fixture::new("walk-tier");
    let project = f
        .dir
        .path
        .join("show")
        .join(".hikari")
        .join("dictionary.txt");
    f.checker.set_project_words(project.clone());
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,aaa bbb\n"
    ));
    let first = line_ids(&session)[0];
    select_only(&mut session, first);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();
    assert!(walk.next(&mut f.checker, &mut session, options));
    assert!(walk.add_word(
        &mut f.checker,
        &mut session,
        "aaa",
        options,
        WordTier::Project
    ));
    assert_eq!(walk.current().unwrap().word, "bbb");
    assert_eq!(read_bytes(&project), b"aaa\n");
    assert!(f.checker.added_words().is_empty());
}

// parity: Spelling.UserDictionaryReadsPerPlatform
#[test]
fn user_dictionary_reads_per_platform() {
    let mut f = Fixture::new("udic-platform");
    write_file(
        &f.checker.user_dictionary(),
        b"\xEF\xBB\xBFalpha\r\n\r\nbeta\x1Agamma\r",
    );
    #[cfg(windows)]
    {
        assert_eq!(
            read_user_dictionary(&f.checker.user_dictionary()).as_deref(),
            Some("alpha\n\nbeta")
        );
        assert_eq!(f.checker.added_words(), vec!["alpha", "beta"]);
    }
    #[cfg(not(windows))]
    {
        assert_eq!(
            read_user_dictionary(&f.checker.user_dictionary()).as_deref(),
            Some("alpha\r\n\r\nbeta\x1Agamma\r")
        );
        assert_eq!(f.checker.added_words(), vec!["alpha", "", "beta\x1Agamma"]);
    }
    write_file(&f.checker.user_dictionary(), b"\xFF\xFEa\0\r\0\n\0b\0");
    assert_eq!(
        read_user_dictionary(&f.checker.user_dictionary()).as_deref(),
        Some("a\r\nb")
    );
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    assert_eq!(f.log.lock().unwrap().added, vec!["a", "b"]);
}

// parity: Spelling.DictionaryFoldersInSearchOrder
#[test]
fn dictionary_folders_in_search_order() {
    let f = Fixture::new("folders");
    let bundled = f.dir.path.join("bundled");
    write_file(&bundled.join("en_US.aff"), b"");
    write_file(&bundled.join("en_US.dic"), b"1\nbundled\n");
    write_file(&bundled.join("pl.aff"), b"");
    write_file(&bundled.join("pl.dic"), b"1\nkot\n");

    let listed = available_dictionaries_in_folders(&[&f.dir.path, &bundled]);
    assert_eq!(listed, vec!["en_US", "pl"]);

    let mut both = SpellChecker::new(
        vec![f.dir.path.clone(), bundled.clone()],
        Some(FakeSpelling::loader(None)),
    );
    assert_eq!(both.initialize("pl"), SpellStatus::Ready);
    assert!(both.check_word("kot", false));
    assert_eq!(both.initialize("en_US"), SpellStatus::Ready);
    assert!(both.check_word("Hello", false));
    assert!(!both.check_word("bundled", true));
    assert_eq!(both.user_dictionary(), f.dir.path.join("UserDic.udic"));
    assert!(both.add_word("Hikari", WordTier::Mine));
    assert!(f.dir.path.join("UserDic.udic").exists());
    assert!(!bundled.join("UserDic.udic").exists());
    assert_eq!(both.initialize("de"), SpellStatus::NoDictionary);
}

// parity: Spelling.PluginDictionariesComeAfterTheFolders
#[test]
fn plugin_dictionaries_come_after_the_folders() {
    let mut f = Fixture::new("plugins");
    let plugin = f.dir.path.join("plugin");
    write_file(&plugin.join("pl.aff"), b"");
    write_file(&plugin.join("pl.dic"), b"1\nkot\n");
    write_file(&plugin.join("en_US.aff"), b"");
    write_file(&plugin.join("en_US.dic"), b"1\nplugin\n");

    assert_eq!(f.checker.initialize("pl"), SpellStatus::NoDictionary);
    f.checker.set_plugin_dictionaries(vec![
        PluginDictionary {
            plugin_id: "x".into(),
            plugin_name: "X".into(),
            label: "Polski".into(),
            language: "pl".into(),
            aff: plugin.join("pl.aff"),
            dic: plugin.join("pl.dic"),
        },
        PluginDictionary {
            plugin_id: "x".into(),
            plugin_name: "X".into(),
            label: "Mine".into(),
            language: "en_US".into(),
            aff: plugin.join("en_US.aff"),
            dic: plugin.join("en_US.dic"),
        },
    ]);
    assert_eq!(f.checker.initialize("pl"), SpellStatus::Ready);
    assert!(f.checker.check_word("kot", false));
    assert!(f.checker.check_word("Hello", true));
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    assert!(f.checker.check_word("Hello", false));
    assert!(!f.checker.check_word("plugin", true));
    fs::remove_file(plugin.join("pl.dic")).unwrap();
    assert_eq!(f.checker.initialize("pl"), SpellStatus::NoDictionary);
}

// parity: Spelling.MultilingualRoutesWordsByScript
#[test]
fn multilingual_routes_words_by_script() {
    let f = Fixture::new("multi");
    let folder = &f.dir.path;
    write_file(&folder.join("pl.aff"), b"SET UTF-8\n");
    write_file(&folder.join("pl.dic"), b"3\nAla\nma\nkota\n");
    write_file(&folder.join("ko_KR.aff"), b"SET UTF-8\n");
    write_file(
        &folder.join("ko_KR.dic"),
        "2\n안녕하세요\n세계\n".as_bytes(),
    );
    write_file(&folder.join("ta.aff"), b"SET UTF-8\n");
    write_file(&folder.join("ta.dic"), "1\nவணக்கம்\n".as_bytes());
    write_file(
        &folder.join("custom.aff"),
        "SET UTF-8\nTRY αει\n".as_bytes(),
    );
    write_file(&folder.join("custom.dic"), "1\nγειά\n".as_bytes());
    write_file(
        &f.checker.user_dictionary(),
        "\u{FEFF}Hikari\n서울".as_bytes(),
    );

    let loaded = Arc::new(Mutex::new(Vec::<String>::new()));
    let inner = FakeSpelling::loader(None);
    let loaded_clone = Arc::clone(&loaded);
    let loader: SpellingBackendLoader = Arc::new(move |aff: &Path, dic: &Path| {
        loaded_clone
            .lock()
            .unwrap()
            .push(dic.file_stem().unwrap().to_string_lossy().into_owned());
        inner(aff, dic)
    });
    let mut multi = SpellChecker::from_folder(folder.clone(), Some(loader));
    assert_eq!(multi.initialize("en_US"), SpellStatus::Ready);
    assert_eq!(*loaded.lock().unwrap(), vec!["en_US"]);
    assert!(multi.check_word("Hello", true));
    assert!(multi.check_word("kota", true));
    assert!(multi.check_word("Hikari", true));
    assert!(!multi.check_word("wrold", true));
    assert!(!multi.check_word("kotta", true));
    {
        let mut names = loaded.lock().unwrap().clone();
        names.sort();
        assert_eq!(names, vec!["en_US", "pl"]);
    }
    assert!(multi.check_word("안녕하세요", true));
    assert!(multi.check_word("서울", true));
    assert!(!multi.check_word("세게계", true));
    assert!(multi.check_word("வணக்கம்", true));
    assert!(!multi.check_word("வணக்கமம்", true));
    assert!(multi.check_word("γειά", true));
    assert!(!multi.check_word("γεια", true));
    assert_eq!(loaded.lock().unwrap().len(), 5);
    assert!(multi.check_word("привет", true));
    assert!(multi.check_word("こんにちは", true));
    assert!(multi.check_word("Привет세계", true));
    assert!(!multi.check_word("Seoul세게계", true));
    assert!(multi.check_word("123", true));
    assert!(!multi.check_word("١wrold", true));
    assert!(!multi.check_word("", true));
    assert!(multi.add_word("세게계", WordTier::Mine));
    assert!(multi.check_word("세게계", true));
    assert!(multi.remove_words(&["세게계"]));
    assert!(!multi.check_word("세게계", true));
    assert_eq!(multi.initialize("pl"), SpellStatus::Ready);
    assert!(multi.check_word("Hello", true));
    assert!(multi.check_word("안녕하세요", true));
    assert!(!multi.check_word("wrold", true));
}

// parity: Spelling.MultilingualMarksWaitForNoLoad
#[test]
fn multilingual_marks_wait_for_no_load() {
    let f = Fixture::new("async-load");
    write_file(&f.dir.path.join("ko_KR.aff"), b"SET UTF-8\n");
    write_file(&f.dir.path.join("ko_KR.dic"), "1\n세계\n".as_bytes());

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let done = Arc::new((Mutex::new(0usize), Condvar::new()));
    let inner = FakeSpelling::loader(None);
    let gate_worker = Arc::clone(&gate);
    let loader: SpellingBackendLoader = Arc::new(move |aff: &Path, dic: &Path| {
        if dic.file_stem().and_then(|s| s.to_str()) == Some("ko_KR") {
            let (lock, cv) = &*gate_worker;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
        }
        inner(aff, dic)
    });
    let mut multi = SpellChecker::from_folder(f.dir.path.clone(), Some(loader));
    let done_cb = Arc::clone(&done);
    multi.set_loaded_handler(move || {
        let (lock, cv) = &*done_cb;
        let mut count = lock.lock().unwrap();
        *count += 1;
        cv.notify_all();
    });

    assert_eq!(multi.initialize("en_US"), SpellStatus::Ready);
    assert_eq!(multi.check_word_with_status("세게계", false), (true, true));
    assert_eq!(multi.check_word_with_status("세게계", false), (true, true));
    assert!(!multi.check_word("wrold", false));
    assert_eq!(*done.0.lock().unwrap(), 0);

    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    {
        let (lock, cv) = &*done;
        let mut count = lock.lock().unwrap();
        while *count < 1 {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for ko_KR load");
            let (guard, _) = cv.wait_timeout(count, rem).unwrap();
            count = guard;
        }
    }
    assert!(!multi.check_word("세게계", false));
    assert!(multi.check_word("세계", false));
    assert_eq!(*done.0.lock().unwrap(), 1);
}

// parity: Spelling.MultilingualSuggestionsFollowThePrimaryThenTheNeighbours
#[test]
fn multilingual_suggestions_follow_the_primary_then_the_neighbours() {
    let mut f = Fixture::new("suggest");
    let folder = &f.dir.path;
    write_file(&folder.join("en_US.dic"), b"3\nHello\nthe\ncot\n");
    write_file(&folder.join("pl.aff"), b"");
    write_file(&folder.join("pl.dic"), b"5\nAla\nma\nkot\nkota\ncot\n");
    write_file(&folder.join("ko_KR.aff"), b"");
    write_file(&folder.join("ko_KR.dic"), "1\n세계\n".as_bytes());

    let polish = ["Ala", "ma", "kott"];
    let english = ["Hello", "the", "kott"];

    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    assert_eq!(
        f.checker.suggestions("kott", &polish),
        vec!["cot", "kot", "kota"]
    );
    assert_eq!(
        f.checker.suggestions::<&str>("kott", &[]),
        vec!["cot", "kot", "kota"]
    );
    assert_eq!(f.checker.initialize("pl"), SpellStatus::Ready);
    assert_eq!(
        f.checker.suggestions("kott", &english),
        vec!["kot", "kota", "cot"]
    );
    assert_eq!(f.checker.initialize("ko_KR"), SpellStatus::Ready);
    assert_eq!(
        f.checker.suggestions("kott", &polish),
        vec!["kot", "kota", "cot"]
    );
    assert_eq!(
        f.checker.suggestions("kott", &english),
        vec!["cot", "kot", "kota"]
    );
    assert_eq!(f.checker.suggestions::<&str>("세게", &[]), vec!["세계"]);
    assert_eq!(
        line_words(r"{\i1}Ala ma kott, 42", SubtitleFormat::Ass, &f.text),
        vec!["Ala", "ma", "kott"]
    );

    let mut session = load_session(&format!(
        "{HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Ala ma kott\n"
    ));
    let mut walk = SpellCheckWalk::new(f.text.clone());
    assert!(walk.next(&mut f.checker, &mut session, WalkOptions::default()));
    assert_eq!(
        walk.current().unwrap().suggestions,
        vec!["kot", "kota", "cot"]
    );
}

// parity: Spelling.WalkFindsIgnoresAndSkips
#[test]
fn walk_finds_ignores_and_skips() {
    let mut f = Fixture::new("walk-skip");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold\n\
         Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,cmnt\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Teh WROLD is BAD\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{{\\i1}}good{{\\i0}} txet\n"
    ));
    let ids = line_ids(&session);
    select_only(&mut session, ids[0]);

    let mut walk = SpellCheckWalk::new(f.text.clone());
    let mut options = WalkOptions::default();
    assert!(walk.next(&mut f.checker, &mut session, options));
    let cur = walk.current().unwrap();
    assert_eq!(cur.word, "wrold");
    assert_eq!(cur.line, ids[0]);
    assert_eq!(cur.start, 6);
    assert_eq!(cur.end, 11);
    assert_eq!(cur.suggestions.first().map(String::as_str), Some("world"));

    walk.ignore(&mut f.checker, &mut session, options);
    assert_eq!(walk.current().unwrap().word, "cmnt");
    assert_eq!(session.selection().active, Some(ids[1]));
    assert_eq!(session.selection().selected, BTreeSet::from([ids[1]]));

    walk.ignore(&mut f.checker, &mut session, options);
    assert_eq!(walk.current().unwrap().word, "Teh");
    walk.ignore_all(&mut f.checker, &mut session, "wrold", options);
    assert_eq!(walk.current().unwrap().word, "Teh");
    walk.ignore_all(&mut f.checker, &mut session, "teh", options);
    assert_eq!(walk.current().unwrap().word, "BAD");
    walk.ignore(&mut f.checker, &mut session, options);
    assert_eq!(walk.current().unwrap().word, "txet");
    assert_eq!(walk.current().unwrap().start, 15);
    walk.ignore(&mut f.checker, &mut session, options);
    assert!(walk.current().is_none());
    assert_eq!(session.history_size(), 1);

    select_only(&mut session, ids[0]);
    let mut fresh = SpellCheckWalk::new(f.text.clone());
    options = WalkOptions {
        ignore_comments: true,
        ignore_upper_case: true,
    };
    assert!(fresh.next(&mut f.checker, &mut session, options));
    fresh.ignore(&mut f.checker, &mut session, options);
    assert_eq!(fresh.current().unwrap().word, "Teh");
    fresh.ignore(&mut f.checker, &mut session, options);
    assert_eq!(fresh.current().unwrap().word, "txet");
}

// parity: Spelling.ReplaceIsOneStepAndSkipsTheSameOffset
#[test]
fn replace_is_one_step_and_skips_the_same_offset() {
    let mut f = Fixture::new("walk-replace");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Teh wo{{\\i1}}rdd\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,xyz txet\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,abc\n"
    ));
    let first = line_ids(&session)[0];
    select_only(&mut session, first);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();

    assert!(walk.next(&mut f.checker, &mut session, options));
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "", options),
        Ok(WalkResult::Unchanged)
    );
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "The", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(session.history_size(), 2);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting spelling errors"
    );
    assert_eq!(line_text_str(&session, 0), r"The wo{\i1}rdd");
    assert_eq!(walk.current().unwrap().word, "wordd");
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "world", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(line_text_str(&session, 0), r"The wo{\i1}rld");
    assert_eq!(walk.current().unwrap().word, "xyz");
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "qqq", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(walk.current().unwrap().word, "txet");
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "text", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(walk.current().unwrap().word, "abc");
    assert_eq!(session.history_size(), 5);

    let mut two = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,qqq\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,abc def\n"
    ));
    let top = line_ids(&two)[0];
    select_only(&mut two, top);
    let mut quirk = SpellCheckWalk::new(f.text.clone());
    assert!(quirk.next(&mut f.checker, &mut two, options));
    assert_eq!(
        quirk.replace(&mut f.checker, &mut two, "good", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(quirk.current().unwrap().word, "def");
}

// parity: Spelling.ReplaceAllKeepsCaseAndTranslationQuirk
#[test]
fn replace_all_keeps_case_and_translation_quirk() {
    let mut f = Fixture::new("replace-all");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,wrold Wrold WROLD\n\
         Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,wrold\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{{wrold}} wroldly\n"
    ));
    let first = line_ids(&session)[0];
    select_only(&mut session, first);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions {
        ignore_comments: true,
        ignore_upper_case: false,
    };
    assert!(walk.next(&mut f.checker, &mut session, options));
    assert_eq!(
        walk.replace_all(&mut f.checker, &mut session, "wrold", "WoRlD", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(session.history_size(), 2);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting spelling errors"
    );
    assert_eq!(line_text_str(&session, 0), "world World WORLD");
    assert_eq!(line_text_str(&session, 1), "wrold");
    assert_eq!(line_text_str(&session, 2), "{wrold} wroldly");
    assert_eq!(
        walk.replace_all(&mut f.checker, &mut session, "zzz", "x", options),
        Ok(WalkResult::NothingReplaced)
    );
    assert_eq!(
        walk.replace_all(&mut f.checker, &mut session, "", "x", options),
        Ok(WalkResult::Unchanged)
    );
    assert_eq!(session.history_size(), 2);

    let mut tl = load_session(&format!(
        "[Script Info]\nTLMode: Yes\n\n{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,wrold\n"
    ));
    let line = line_ids(&tl)[0];
    select_only(&mut tl, line);
    assert!(spells_translation(tl.document()));
    let mut tl_walk = SpellCheckWalk::new(f.text.clone());
    assert!(!tl_walk.next(&mut f.checker, &mut tl, options));
    assert_eq!(
        tl_walk.replace_all(&mut f.checker, &mut tl, "wrold", "world", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(line_text_str(&tl, 0), "wrold");
    assert_eq!(line_translation_str(&tl, 0), "world");
}

// parity: Spelling.WalkTalliesWhatItDidAndTheLinesItChecked
#[test]
fn walk_tallies_what_it_did_and_the_lines_it_checked() {
    let mut f = Fixture::new("tally");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,zzz\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Teh wrold\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,wrold aaa\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,bbb ccc\n"
    ));
    let ids = line_ids(&session);
    select_only(&mut session, ids[1]);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();

    assert_eq!(walk.lines_checked(session.document()), 0);
    assert!(walk.next(&mut f.checker, &mut session, options));
    assert_eq!(walk.current().unwrap().word, "Teh");
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "The", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(
        walk.replace_all(&mut f.checker, &mut session, "wrold", "world", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(walk.current().unwrap().word, "aaa");
    assert!(walk.add_word(&mut f.checker, &mut session, "aaa", options, WordTier::Mine));
    walk.ignore(&mut f.checker, &mut session, options);
    walk.ignore_all(&mut f.checker, &mut session, "ccc", options);
    assert!(walk.current().is_none());
    assert_eq!(walk.tally().found, 5);
    assert_eq!(walk.tally().replaced, 3);
    assert_eq!(walk.tally().ignored, 2);
    assert_eq!(walk.tally().added, 1);
    assert_eq!(walk.lines_checked(session.document()), 3);

    assert!(!walk.activated(&mut f.checker, &mut session, options, false));
    select_only(&mut session, ids[0]);
    assert!(walk.activated(&mut f.checker, &mut session, options, false));
    assert_eq!(walk.current().unwrap().word, "zzz");
    assert_eq!(walk.lines_checked(session.document()), 4);
    walk.ignore(&mut f.checker, &mut session, options);
    assert_eq!(walk.current().unwrap().word, "bbb");
    assert_eq!(walk.tally().found, 6);
}

// parity: Spelling.AddWordAndActivation
#[test]
fn add_word_and_activation() {
    let mut f = Fixture::new("add-activate");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,aaa bbb\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,ccc\n"
    ));
    let ids = line_ids(&session);
    select_only(&mut session, ids[0]);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();

    assert!(walk.next(&mut f.checker, &mut session, options));
    assert!(walk.add_word(&mut f.checker, &mut session, "aaa", options, WordTier::Mine));
    assert_eq!(walk.current().unwrap().word, "bbb");
    assert_eq!(f.checker.added_words(), vec!["aaa"]);
    assert!(!walk.activated(&mut f.checker, &mut session, options, false));

    select_only(&mut session, ids[1]);
    assert!(walk.activated(&mut f.checker, &mut session, options, false));
    assert_eq!(walk.current().unwrap().word, "ccc");

    let second = ids[1];
    session
        .run(Command::new(
            b"Line editing".to_vec(),
            session.revision(),
            BTreeSet::from([second]),
            false,
            move |doc: &mut SubtitleDocument| {
                let mut l = (**doc.line(second).unwrap()).clone();
                l.text = b"ddd ccc".to_vec();
                doc.replace_line(SharedLine::new(l))
            },
        ))
        .unwrap();
    assert!(walk.activated(&mut f.checker, &mut session, options, false));
    assert_eq!(walk.current().unwrap().word, "ddd");
    walk.ignore(&mut f.checker, &mut session, options);
    walk.ignore(&mut f.checker, &mut session, options);
    assert!(walk.current().is_none());
    assert!(!walk.activated(&mut f.checker, &mut session, options, false));

    select_only(&mut session, ids[0]);
    assert!(walk.activated(&mut f.checker, &mut session, options, false));
    assert_eq!(walk.current().unwrap().word, "bbb");
}

// parity: Spelling.EditorReplacementCommitsTheDraft
#[test]
fn editor_replacement_commits_the_draft() {
    let mut f = Fixture::new("editor-replace");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,good\n"
    ));
    let line = line_ids(&session)[0];
    select_only(&mut session, line);
    assert!(session.edit_draft(
        line,
        &DraftChange {
            text: Some(b"good wrold}".to_vec()),
            start: Some(DocumentTime::from_microseconds(1_500_000)),
            ..DraftChange::default()
        }
    ));
    let marks = editor_marks(
        "good wrold}",
        SubtitleFormat::Ass,
        &mut f.checker,
        &f.text,
        false,
    );
    assert_eq!(marks.marks.len(), 2);
    assert_eq!(marks.marks[0].range, 10..11);
    assert_eq!(marks.marks[1].range, 5..10);
    assert_eq!(marks.misspell_at(9), Some(1));
    assert_eq!(marks.misspell_at(10), None);
    assert!(editor_marks("", SubtitleFormat::Ass, &mut f.checker, &f.text, false).is_empty());

    let misspell = match &marks.marks[1].kind {
        SpellMarkKind::Misspell(m) => m,
        SpellMarkKind::Bracket => panic!("expected misspell"),
    };
    let caret = replace_in_editor(&mut session, line, false, misspell, "world").unwrap();
    assert_eq!(caret, 10);
    assert_eq!(session.history_size(), 2);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting spelling errors in the text field"
    );
    assert_eq!(line_text_str(&session, 0), "good world}");
    assert_eq!(
        session
            .document()
            .lines()
            .next()
            .unwrap()
            .start
            .value
            .microseconds(),
        1_500_000
    );
    assert!(session.draft_line().is_none());
}

// parity: Spelling.WalkReachesHiddenLines
#[test]
fn walk_reaches_hidden_lines() {
    let mut f = Fixture::new("hidden");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,good\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,wrold\n"
    ));
    let ids = line_ids(&session);
    let (first, hidden) = (ids[0], ids[1]);
    session
        .run(Command::new(
            b"Filtering".to_vec(),
            session.revision(),
            BTreeSet::from([hidden]),
            false,
            move |doc: &mut SubtitleDocument| {
                let mut l = (**doc.line(hidden).unwrap()).clone();
                l.visibility = LineVisibility::Hidden;
                doc.replace_line(SharedLine::new(l))
            },
        ))
        .unwrap();
    select_only(&mut session, first);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    assert!(walk.next(&mut f.checker, &mut session, WalkOptions::default()));
    assert_eq!(walk.current().unwrap().word, "wrold");
    assert_eq!(session.selection().active, Some(hidden));
    assert_eq!(session.selection().selected, BTreeSet::from([hidden]));
}

// parity: Spelling.WalkRefusedByABlockedDraft
#[test]
fn walk_refused_by_a_blocked_draft() {
    let mut f = Fixture::new("blocked-draft");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,good\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,wrold\n"
    ));
    let ids = line_ids(&session);
    let first = ids[0];
    select_only(&mut session, first);
    assert!(session.edit_draft(
        first,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(0)),
            ..DraftChange::default()
        }
    ));
    assert!(session.draft_problem().is_some());

    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();
    assert!(!walk.next(&mut f.checker, &mut session, options));
    assert!(walk.refused());
    assert!(walk.current().is_none());
    assert_eq!(session.selection().active, Some(first));
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "world", options),
        Ok(WalkResult::Unchanged)
    );
    assert!(!walk.activated(&mut f.checker, &mut session, options, false));
    session.discard_draft();
    assert!(walk.activated(&mut f.checker, &mut session, options, false));
    assert!(!walk.refused());
    assert_eq!(walk.current().unwrap().word, "wrold");
    assert_eq!(session.selection().active, Some(ids[1]));
}

// parity: Spelling.StaleWordRestarts
#[test]
fn stale_word_restarts() {
    let mut f = Fixture::new("stale");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,good wrold\n"
    ));
    let line = line_ids(&session)[0];
    select_only(&mut session, line);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();

    assert!(walk.next(&mut f.checker, &mut session, options));
    assert!(!walk.stale(&session, false));
    assert!(walk.stale(&session, true));
    assert!(session.edit_draft(
        line,
        &DraftChange {
            text: Some(b"xyz good wrold".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(!walk.stale(&session, false));
    assert!(session.commit_draft());
    assert!(walk.stale(&session, false));
    walk.restart(&mut f.checker, &mut session, options);
    assert_eq!(walk.current().unwrap().word, "xyz");
    assert_eq!(walk.current().unwrap().start, 0);
    assert!(!walk.stale(&session, false));
}

#[test]
fn enabling_spell_checker_after_starting_disabled_shows_marks_immediately_issue_1793() {
    let mut f = Fixture::new("issue-1793");
    let invalidations = Arc::new(Mutex::new(Vec::<u64>::new()));
    let inv_cb = Arc::clone(&invalidations);
    f.checker.set_invalidated_handler(move |generation| {
        inv_cb.lock().unwrap().push(generation);
    });

    // Window starts with Check spelling off (never initialized yet).
    assert_eq!(f.checker.set_enabled(false), None);
    let mut scratch = SpellScratch::new();
    let mut marks = SpellMarks::default();
    let status = f.checker.editor_marks_into(
        "Hello wrold",
        SubtitleFormat::Ass,
        &f.text,
        false,
        &mut scratch,
        &mut marks,
    );
    assert_eq!(status, SpellCheckStatus::Ready);
    assert!(marks.is_empty());
    assert!(!f.checker.ready());

    // Turning Check spelling on must immediately load the dictionary and invalidate marks
    // without requiring a separate set_language() or restart (#1793).
    let gen_before = f.checker.generation();
    assert_eq!(f.checker.set_enabled(true), Some(SpellStatus::Ready));
    assert!(f.checker.generation() > gen_before);
    assert!(f.checker.is_active());

    let status_after = f.checker.editor_marks_into(
        "Hello wrold",
        SubtitleFormat::Ass,
        &f.text,
        false,
        &mut scratch,
        &mut marks,
    );
    assert_eq!(status_after, SpellCheckStatus::Ready);
    assert_eq!(marks.marks.len(), 1);
    assert_eq!(marks.marks[0].range, 6..11);

    // Toggling off clears marks immediately and bumps generation again.
    let gen_on = f.checker.generation();
    assert_eq!(f.checker.set_enabled(false), None);
    assert!(f.checker.generation() > gen_on);
    f.checker.editor_marks_into(
        "Hello wrold",
        SubtitleFormat::Ass,
        &f.text,
        false,
        &mut scratch,
        &mut marks,
    );
    assert!(marks.is_empty());
    assert!(invalidations.lock().unwrap().len() >= 3);
}

#[test]
fn shared_spell_checker_computes_suggestions_off_ui_thread() {
    let mut f = Fixture::new("shared-suggest");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let pool = Arc::new(TaskPool::new(1));
    let shared = SharedSpellChecker::new(f.checker, Arc::clone(&pool));
    let caller_thread = std::thread::current().id();
    let result = Arc::new((Mutex::new(None), Condvar::new()));
    let result_cb = Arc::clone(&result);
    shared.suggest_async("wrold".into(), Vec::new(), move |suggestions| {
        assert_ne!(std::thread::current().id(), caller_thread);
        let (lock, cv) = &*result_cb;
        *lock.lock().unwrap() = Some(suggestions);
        cv.notify_all();
    });
    let (lock, cv) = &*result;
    let mut guard = lock.lock().unwrap();
    while guard.is_none() {
        guard = cv.wait(guard).unwrap();
    }
    assert_eq!(
        guard.as_ref().unwrap().first().map(String::as_str),
        Some("world")
    );
}
