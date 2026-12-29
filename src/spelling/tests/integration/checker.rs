use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, Selection};
use hikari_spelling::fake::{FakeSpelling, FakeSpellingLog, ascii_spelling_text};
use hikari_spelling::{
    PluginDictionary, SharedSpellChecker, SpellCheckStatus, SpellCheckWalk, SpellChecker,
    SpellMarkKind, SpellMarks, SpellScratch, SpellStatus, SpellingText, WalkOptions, WalkResult,
    WordTier, append_to_project_words, append_to_word_list, available_dictionaries, editor_marks,
    legacy_spelling_text, line_words, merge_dictionary_folder, read_user_dictionary,
    read_word_list, user_dictionary_entries,
};
use hikari_subtitle::{LineId, SubtitleFormat};
use hikari_task_pool::TaskPool;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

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

#[test]
fn user_words_stay_unchanged_when_the_file_cannot_be_saved() {
    let mut f = Fixture::new("unsaved");
    let file = f.checker.user_dictionary();
    write_file(&file, b"kotek");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut blocked = file.clone().into_os_string();
    blocked.push(format!(".{}.part", std::process::id()));
    fs::create_dir(blocked).unwrap();

    assert!(!f.checker.add_word("wrold", WordTier::Mine));
    assert!(!f.checker.check_word("wrold", false));
    assert!(!f.checker.remove_words(&["kotek"]));
    assert!(f.checker.check_word("kotek", false));
    assert_eq!(read_bytes(&file), b"kotek");
}

#[cfg(unix)]
#[test]
fn an_unreadable_word_list_is_not_replaced() {
    let mut f = Fixture::new("unreadable");
    let file = f.checker.user_dictionary();
    std::os::unix::fs::symlink(&file, &file).unwrap();
    assert!(fs::read(&file).is_err());

    assert!(!f.checker.add_user_word("wrold"));
    assert!(!append_to_word_list(&file, "wrold"));
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
}

#[test]
fn merging_an_old_dictionary_folder_keeps_every_word_and_file() {
    let dir = TempDir::new("merge-folder");
    let old = dir.path.join("Dictionary");
    let current = dir.path.join("dictionaries");
    let words = |folder: &Path| {
        user_dictionary_entries(&read_user_dictionary(&folder.join("UserDic.udic")).unwrap())
    };

    write_file(&old.join("UserDic.udic"), b"\xEF\xBB\xBFshared\nnew");
    write_file(&current.join("UserDic.udic"), b"Gda\xF1sk\r\nshared\r\n");
    for (file, content) in [
        ("th_TH.aff", "old"),
        ("th_TH.dic", "old"),
        ("en_US.aff", "same"),
        ("en_US.dic", "old"),
        ("pl_PL.aff", "same"),
        ("pl_PL.dic", "old"),
    ] {
        write_file(&old.join(file), content.as_bytes());
    }
    write_file(&current.join("en_US.aff"), b"same");
    write_file(&current.join("en_US.dic"), b"current");
    write_file(&current.join("pl_PL.aff"), b"same");

    merge_dictionary_folder(&old, &current).unwrap();
    assert_eq!(words(&current), ["Gda\u{f1}sk", "shared", "new"]);
    assert_eq!(read_bytes(&current.join("th_TH.aff")), b"old");
    assert_eq!(read_bytes(&current.join("th_TH.dic")), b"old");
    assert_eq!(read_bytes(&current.join("pl_PL.dic")), b"old");
    assert_eq!(read_bytes(&current.join("en_US.dic")), b"current");
    let kept = dir.path.join("Dictionary-merged");
    assert_eq!(read_bytes(&kept.join("en_US.dic")), b"old");
    assert!(!old.exists());

    write_file(&old.join("UserDic.udic"), b"later");
    merge_dictionary_folder(&old, &current).unwrap();
    assert_eq!(words(&current), ["Gda\u{f1}sk", "shared", "new", "later"]);
    assert_eq!(words(&kept), ["shared", "new"]);
    assert_eq!(words(&dir.path.join("Dictionary-merged-2")), ["later"]);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&current, &old).unwrap();
        merge_dictionary_folder(&old, &current).unwrap();
        assert!(old.exists());
        assert_eq!(words(&current).len(), 4);
    }
}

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

#[cfg(unix)]
fn link_folder(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_folder(target: &Path, link: &Path) {
    let junction = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([link, target])
        .output()
        .unwrap();
    assert!(junction.status.success(), "{junction:?}");
}

/// `false` where Windows allows file links only to administrators.
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(target, link);
    linked.is_ok()
}

fn remove_link(link: &Path) {
    fs::remove_file(link)
        .or_else(|_| fs::remove_dir(link))
        .unwrap();
}

#[test]
fn a_projects_words_stay_in_the_project() {
    let dir = TempDir::new("project-links");
    let (project, elsewhere) = (dir.path.join("show"), dir.path.join("elsewhere"));
    let folder = project.join(".hikari");
    let list = folder.join("dictionary.txt");
    let theirs = elsewhere.join("dictionary.txt");
    write_file(&theirs, b"theirs\n");
    fs::create_dir(&project).unwrap();

    link_folder(&elsewhere, &folder);
    assert_eq!(read_bytes(&list), b"theirs\n");
    assert!(!append_to_project_words(&list, "Hikaru"));
    remove_link(&folder);

    fs::create_dir(&folder).unwrap();
    let linked = link_file(&theirs, &list);
    assert!(linked || cfg!(windows));
    if linked {
        assert!(!append_to_project_words(&list, "Hikaru"));
        remove_link(&list);
    }
    assert_eq!(read_bytes(&theirs), b"theirs\n");
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);

    assert!(append_to_project_words(&list, "Hikaru"));
    assert_eq!(read_bytes(&list), b"Hikaru\n");
}

#[test]
fn the_walk_adds_to_the_chosen_tier() {
    let mut f = Fixture::new("walk-tier");
    let project = f
        .dir
        .path
        .join("show")
        .join(".hikari")
        .join("dictionary.txt");
    fs::create_dir(f.dir.path.join("show")).unwrap();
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
            changed: [None; 2],
        },
        PluginDictionary {
            plugin_id: "x".into(),
            plugin_name: "X".into(),
            label: "Mine".into(),
            language: "en_US".into(),
            aff: plugin.join("en_US.aff"),
            dic: plugin.join("en_US.dic"),
            changed: [None; 2],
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

#[test]
fn replacements_reach_the_saved_file() {
    let mut f = Fixture::new("walk-save");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let path = f.dir.path.join("script.ass");
    let script = |first: &str, second: &str| {
        format!(
            "{HEADER}\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{first}\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{second}\n"
        )
    };
    write_file(&path, script("Hello wrold", "Hello txet").as_bytes());
    let mut session = load_session(&String::from_utf8(read_bytes(&path)).unwrap());
    let first = line_ids(&session)[0];
    select_only(&mut session, first);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();
    assert!(walk.next(&mut f.checker, &mut session, options));
    assert!(
        walk.replace(&mut f.checker, &mut session, "world", options)
            .is_ok()
    );
    assert!(
        walk.replace_all(&mut f.checker, &mut session, "txet", "text", options)
            .is_ok()
    );
    write_file(&path, &encode_ass(session.parts(), SaveOptions::default()));
    assert_eq!(
        read_bytes(&path),
        script("Hello world", "Hello text").as_bytes()
    );
}

#[test]
fn replace_continues_with_a_word_at_the_same_offset_of_the_next_line() {
    let mut f = Fixture::new("walk-offset");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,wrold\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,txet good\n"
    ));
    let ids = line_ids(&session);
    select_only(&mut session, ids[0]);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();
    assert!(walk.next(&mut f.checker, &mut session, options));
    assert_eq!(
        walk.replace(&mut f.checker, &mut session, "world", options),
        Ok(WalkResult::Replaced)
    );
    let current = walk.current().unwrap();
    assert_eq!((current.line, current.word.as_str()), (ids[1], "txet"));
}

#[test]
fn replace_all_in_translation_mode_changes_only_translations() {
    let mut f = Fixture::new("walk-translation");
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
    let mut session = load_session(&format!(
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n{HEADER}\
         Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,txet\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,tx{{\\i1}}et\n\
         Comment: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,txet\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,,\n"
    ));
    let ids = line_ids(&session);
    select_only(&mut session, ids[0]);
    let mut walk = SpellCheckWalk::new(f.text.clone());
    let options = WalkOptions::default();
    assert!(walk.next(&mut f.checker, &mut session, options));
    assert_eq!(
        walk.replace_all(&mut f.checker, &mut session, "txet", "text", options),
        Ok(WalkResult::Replaced)
    );
    let lines: Vec<(&[u8], &[u8])> = session
        .document()
        .lines()
        .map(|line| (line.text.as_slice(), line.translation()))
        .collect();
    assert_eq!(
        lines,
        [
            (b"txet".as_slice(), br"te{\i1}xt".as_slice()),
            (b"txet".as_slice(), b"".as_slice())
        ]
    );
}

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

#[test]
fn enabling_spell_checker_after_starting_disabled_shows_marks_immediately_issue_1793() {
    let mut f = Fixture::new("issue-1793");
    let invalidations = Arc::new(Mutex::new(Vec::<u64>::new()));
    let inv_cb = Arc::clone(&invalidations);
    f.checker.set_invalidated_handler(move |generation| {
        inv_cb.lock().unwrap().push(generation);
    });

    // Window starts with Check spelling off (never initialized yet).
    f.checker.set_enabled(false);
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

    let gen_before = f.checker.generation();
    f.checker.set_enabled(true);
    assert_eq!(f.checker.initialize("en_US"), SpellStatus::Ready);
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
    f.checker.set_enabled(false);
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
fn words_are_pending_while_a_dictionary_opens_and_a_change_meanwhile_is_not_lost() {
    let mut f = Fixture::new("opening");
    write_file(&f.dir.path.join("pl.aff"), b"");
    write_file(&f.dir.path.join("pl.dic"), b"1\nkot\n");

    let mut early = f.checker.start_opening("en_US").load();
    assert_eq!(
        f.checker.check_word_with_status("wrold", true),
        (true, true)
    );
    assert!(f.checker.add_user_word("wrold"));
    assert_eq!(f.checker.finish_opening(&mut early), None);
    let mut loaded = f.checker.start_opening("en_US").load();
    assert_eq!(
        f.checker.finish_opening(&mut loaded),
        Some(SpellStatus::Ready)
    );
    assert!(f.checker.check_word("wrold", true));
    assert!(!f.checker.check_word("txet", true));

    let mut english = f.checker.start_opening("en_US").load();
    assert!(!f.checker.check_word("txet", true));
    let mut polish = f.checker.start_opening("pl").load();
    assert_eq!(
        f.checker.check_word_with_status("Hello", true),
        (true, true)
    );
    assert_eq!(f.checker.finish_opening(&mut english), None);
    assert_eq!(
        f.checker.finish_opening(&mut polish),
        Some(SpellStatus::Ready)
    );
    assert_eq!(f.checker.active_language(), Some("pl"));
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

#[test]
fn thai_spaceless_lines_work_through_checker_and_walk() {
    let dir = TempDir::new("thai-e2e");
    write_file(&dir.path.join("th_TH.aff"), b"SET UTF-8\n");
    write_file(
        &dir.path.join("th_TH.dic"),
        "39\nคง\nเพราะ\nว่า\nแมง\nมุม\nตัว\nนี้\nที่\nเป็น\nฉัน\nยัง\nไม่\nมี\nชื่อ\nชาติ\nก่อน\nเรา\nก็\nด้วย\nนี่\nนะ\nออก\nไป\nหา\nอะไร\nกิน\nหน่อย\nละ\nกัน\nหรือ\nต้อง\nถึง\nจะ\nรู้\nซ้ำ\nไง\nเพิ่ม\nระดับ\nขอ\n"
            .as_bytes(),
    );
    let mut checker = SpellChecker::from_folder(dir.path.clone(), Some(FakeSpelling::loader(None)));
    assert_eq!(checker.initialize("th_TH"), SpellStatus::Ready);
    let spelling = legacy_spelling_text(false);

    let marked = |checker: &mut SpellChecker, text: &str| -> Vec<String> {
        editor_marks(text, SubtitleFormat::Ass, checker, &spelling, true)
            .marks
            .into_iter()
            .filter_map(|m| match m.kind {
                SpellMarkKind::Misspell(ms) => Some(ms.word),
                SpellMarkKind::Bracket => None,
            })
            .collect()
    };

    assert_eq!(
        marked(&mut checker, "คงเพราะว่าแมงมุมตัวนี้ที่เป็นฉันยังไม่มีชื่อ?"),
        Vec::<String>::new()
    );
    assert_eq!(
        marked(&mut checker, "ออกไปหาอะไรกินหน่อยละกัน"),
        Vec::<String>::new()
    );
    assert_eq!(
        marked(&mut checker, "ชาติก่อนเราก็เป็นเกมเมอร์ด้วยนี่นะ"),
        vec!["เกมเมอร์"]
    );
    assert!(checker.add_word("เกมเมอร์", WordTier::Mine));
    assert_eq!(
        marked(&mut checker, "ชาติก่อนเราก็เป็นเกมเมอร์ด้วยนี่นะ"),
        Vec::<String>::new()
    );

    let mut session = load_session(&format!(
        "{HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,คงเพราะว่าแมงมุทตัวนี้\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,หรือว่าต้องเลเวลอัปก่อนถึงจะรู้?\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ขอ{{\\i1}}เลเวลอัป{{\\i0}}ก่อน\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,ไม่รู้ด้วยซ้ำว่าจะอัปเลเวลยังไง\n\
         Dialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,ต้องอัปเล{{\\i1}}เวลก่อน\n"
    ));
    let ids = line_ids(&session);
    select_only(&mut session, ids[0]);
    let mut walk = SpellCheckWalk::new(spelling);
    let options = WalkOptions::default();
    assert!(walk.next(&mut checker, &mut session, options));
    let cur = walk.current().unwrap();
    assert_eq!(cur.word, "มุท");
    assert!(cur.suggestions.iter().any(|s| s == "มุม"));
    assert_eq!(
        walk.replace(&mut checker, &mut session, "มุม", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(walk.current().unwrap().word, "เลเวลอัป");
    assert_eq!(
        walk.replace_all(&mut checker, &mut session, "เลเวลอัป", "เพิ่มระดับ", options),
        Ok(WalkResult::Replaced)
    );
    assert_eq!(walk.current().unwrap().word, "อัปเลเวล");
    assert_eq!(
        walk.replace_all(&mut checker, &mut session, "อัปเลเวล", "เพิ่มระดับ", options),
        Ok(WalkResult::Replaced)
    );
    assert!(walk.current().is_none());

    let line_str =
        |id: LineId| String::from_utf8(session.document().line(id).unwrap().text.clone()).unwrap();
    assert_eq!(line_str(ids[0]), "คงเพราะว่าแมงมุมตัวนี้");
    assert_eq!(line_str(ids[1]), "หรือว่าต้องเพิ่มระดับก่อนถึงจะรู้?");
    assert_eq!(line_str(ids[2]), r"ขอ{\i1}เพิ่มระดับ{\i0}ก่อน");
    assert_eq!(line_str(ids[3]), "ไม่รู้ด้วยซ้ำว่าจะเพิ่มระดับยังไง");
    assert_eq!(line_str(ids[4]), r"ต้องเพิ่ม{\i1}ระดับก่อน");
}
