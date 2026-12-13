use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hikari_document::Command;
use hikari_workspace::side_bars::{
    SideBarId, SideBarStart, default_side_bars, moved, side_bars_json, toggled,
};
use hikari_workspace::{
    LastSessionLock, RestoreKind, SaveSessionError, SessionCloseChoice, SessionCloseThen,
    SessionDocument, SessionDropKind, SessionGeometry, SessionTab, SessionTabRecord,
    SessionTabsController, SessionWindow, StartupPrompt, TabArrangement, VideoLoadState,
    read_session, write_legacy_session, write_session_json,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-session-tabs-{tag}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn session_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/sessions")
        .join(name)
}

fn write_subtitles(path: &Path, text: &str, lines: usize) -> PathBuf {
    let mut content = String::from(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        content.push_str(&format!(
            "Dialogue: 0,0:00:0{}.00,0:00:0{}.00,Default,,0,0,0,,{text} {i}\n",
            i + 1,
            i + 2
        ));
    }
    fs::write(path, content).expect("write subtitles");
    path.to_path_buf()
}

fn write_dummy_media(path: &Path) -> PathBuf {
    fs::write(path, b"hikari-test-media").expect("write dummy media");
    path.to_path_buf()
}

fn edit_first_line(app: &mut SessionTabsController, text: &str) {
    let session = app.target_session_mut().expect("target session");
    let line_id = session.document().lines().next().expect("first line").id;
    let rev = session.revision();
    let new_text = text.as_bytes().to_vec();
    let mut touches = BTreeSet::new();
    touches.insert(line_id);
    session
        .run(Command::new(b"Set text", rev, touches, false, move |doc| {
            let Some(mut line) = doc.line(line_id).cloned() else {
                return false;
            };
            let inner = line.make_mut();
            inner.text = new_text.clone();
            inner.edited = true;
            line.refresh_meta();
            doc.replace_line(line)
        }))
        .expect("edit line");
}

fn load_session(app: &mut SessionTabsController, file: Option<&Path>) -> bool {
    let review = app.review_session(file, &[]);
    if !review.ok {
        return false;
    }
    if review.rows.is_empty() {
        app.finish_close()
    } else {
        let choices: Vec<SessionCloseChoice> = review
            .rows
            .iter()
            .map(|r| SessionCloseChoice::discard(r.id))
            .collect();
        app.resolve_close(&choices)
    }
}

fn read_session_file(path: &Path) -> SessionDocument {
    let bytes = fs::read(path).expect("read session file");
    read_session(&bytes).expect("parse session file")
}

fn legacy_session_bytes() -> Vec<u8> {
    let tab = SessionTab {
        subtitles: String::from("old.ass"),
        ..SessionTab::default()
    };
    write_legacy_session("HikariSub v0.0.2", true, &[tab]).into_bytes()
}

fn write_two_window_session(home: &TempDir, files: &TempDir, closed: bool) {
    let a = SessionTabRecord {
        subtitles: write_subtitles(&files.file("kept-a.ass"), "a", 3)
            .to_string_lossy()
            .into_owned(),
        ..SessionTabRecord::default()
    };
    let b = SessionTabRecord {
        subtitles: write_subtitles(&files.file("kept-b.ass"), "b", 3)
            .to_string_lossy()
            .into_owned(),
        window: 1,
        ..SessionTabRecord::default()
    };
    let first = SessionWindow {
        geometry: Some(SessionGeometry {
            x: 10,
            y: 20,
            width: 800,
            height: 600,
        }),
        current_tab: Some(0),
        ..SessionWindow::default()
    };
    let second = SessionWindow {
        geometry: Some(SessionGeometry {
            x: 900,
            y: 20,
            width: 640,
            height: 480,
        }),
        current_tab: Some(1),
        unknown: String::from(r#"{"future":1}"#),
        ..SessionWindow::default()
    };
    let session = SessionDocument {
        header: String::from("HikariSub"),
        closed,
        tabs: vec![a, b],
        active_tab: Some(1),
        windows: vec![first, second],
    };
    fs::write(
        home.file("last-session.json"),
        write_session_json(&session, Some(closed)),
    )
    .expect("write two window session");
}

// parity: SessionTabsTests::tabTraversalWrapsAndSkipsTheReference
#[test]
fn tab_traversal_wraps_and_skips_the_reference() {
    let dir = TempDir::new("traversal");
    let mut app = SessionTabsController::new();
    assert!(app.open_file(&write_subtitles(&dir.file("one.ass"), "one", 3)));
    app.change_tab(1);
    assert_eq!(app.current_tab(), Some(0));

    assert!(app.open_file(&write_subtitles(&dir.file("two.ass"), "two", 3)));
    assert!(app.open_reference(&write_subtitles(&dir.file("ref.ass"), "ref", 3)));
    assert!(app.open_file(&write_subtitles(&dir.file("three.ass"), "three", 3)));

    assert_eq!(app.tab_titles(), vec!["one.ass", "two.ass", "three.ass"]);
    assert_eq!(app.current_tab(), Some(0));

    let shown_before = app.tab_shown_events().len();
    app.change_tab(1);
    assert_eq!(app.current_tab(), Some(1));
    assert_eq!(app.target_title(), Some("two.ass"));

    let line2 = app
        .target_session()
        .expect("target")
        .document()
        .lines()
        .nth(2)
        .expect("line 2")
        .id;
    assert!(app.select_line(line2));

    app.change_tab(1);
    assert_eq!(app.current_tab(), Some(2));
    app.change_tab(1);
    assert_eq!(app.current_tab(), Some(0));
    app.change_tab(-1);
    assert_eq!(app.current_tab(), Some(2));
    app.change_tab(-1);
    assert_eq!(app.current_tab(), Some(1));
    assert_eq!(app.active_row(), Some(2));
    assert_eq!(app.tab_shown_events().len() - shown_before, 5);
    assert!(app.workspace().reference().is_some());

    app.select_tab(0);
    assert_eq!(app.current_tab(), Some(0));
    app.select_tab(7);
    assert_eq!(app.current_tab(), Some(0));
}

// parity: SessionTabsTests::tabLabelsFollowLegacy
#[test]
fn tab_labels_follow_legacy() {
    let dir = TempDir::new("labels");
    let mut app = SessionTabsController::new();
    let long_name = "a-very-long-subtitle-file-name-for-the-tab-bar.ass";
    assert!(app.open_file(&write_subtitles(&dir.file(long_name), "x", 3)));

    let row = &app.tabs()[0];
    assert_eq!(row.label, &long_name[..40]);
    assert!(row.current);
    assert_eq!(row.tip, format!("{long_name}\n"));

    edit_first_line(&mut app, "changed");
    let line1 = app
        .target_session()
        .expect("target")
        .document()
        .lines()
        .nth(1)
        .expect("line 1")
        .id;
    app.select_line(line1);
    let row = &app.tabs()[0];
    let expected = format!("1*{long_name}");
    assert_eq!(row.label, &expected[..40]);
}

// parity: SessionTabsTests::addPageAppendsAnUntitledTab
#[test]
fn add_page_appends_an_untitled_tab() {
    let home = TempDir::new("add-page-home");
    let files = TempDir::new("add-page-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    let last = app.last_session_path().expect("last session path");

    assert!(app.open_file(&write_subtitles(&files.file("first.ass"), "first", 3)));
    assert!(app.open_file(&write_subtitles(&files.file("second.ass"), "second", 3)));
    fs::remove_file(&last).expect("remove last session");

    app.add_page(false);
    assert_eq!(
        app.tab_titles(),
        vec!["first.ass", "second.ass", "Untitled"]
    );
    assert_eq!(app.current_tab(), Some(2));
    assert!(!last.exists());

    app.add_page(true);
    assert_eq!(app.current_tab(), Some(3));
    assert!(last.exists());
    assert_eq!(read_session_file(&last).tabs.len(), 4);
}

// parity: SessionTabsTests::closingATabShowsTheNextOrTheLast
#[test]
fn closing_a_tab_shows_the_next_or_the_last() {
    let home = TempDir::new("close-tab-home");
    let files = TempDir::new("close-tab-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    for name in ["a.ass", "b.ass", "c.ass", "d.ass"] {
        assert!(app.open_file(&write_subtitles(&files.file(name), name, 3)));
    }
    app.select_tab(1);
    assert!(app.review_close(SessionCloseThen::Close).is_empty());
    assert!(app.finish_close());
    assert_eq!(app.tab_titles(), vec!["a.ass", "c.ass", "d.ass"]);
    assert_eq!(app.target_title(), Some("c.ass"));
    assert_eq!(
        read_session_file(&app.last_session_path().expect("last"))
            .tabs
            .len(),
        3
    );

    app.select_tab(2);
    assert!(app.close_editing_target());
    assert_eq!(app.target_title(), Some("c.ass"));

    app.select_tab(0);
    edit_first_line(&mut app, "unsaved");
    app.select_tab(1);
    let rows = app.review_close_tab(0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "a.ass");
    app.cancel_close();
    assert_eq!(app.tab_titles(), vec!["a.ass", "c.ass"]);

    let rows = app.review_close_tab(0);
    assert!(app.resolve_close(&[SessionCloseChoice::discard(rows[0].id)]));
    assert_eq!(app.tab_titles(), vec!["c.ass"]);
    assert_eq!(app.target_title(), Some("c.ass"));

    assert!(app.review_close_tab(0).is_empty());
    assert!(app.finish_close());
    assert!(app.tab_titles().is_empty());
    assert!(app.workspace().editing_target().is_none());
    assert!(app.tabs().is_empty());
    assert!(app.last_session_summary_names().is_empty());
}

// parity: SessionTabsTests::openingIntoATabKeepsItsPlace
#[test]
fn opening_into_a_tab_keeps_its_place() {
    let dir = TempDir::new("open-in-place");
    let mut app = SessionTabsController::new();
    assert!(app.open_file(&write_subtitles(&dir.file("p.ass"), "p", 3)));
    assert!(app.open_file(&write_subtitles(&dir.file("q.ass"), "q", 3)));
    assert!(app.open_file(&write_subtitles(&dir.file("r.ass"), "r", 3)));
    app.select_tab(1);

    let review = app.review_open(&write_subtitles(&dir.file("s.ass"), "s", 3));
    assert!(review.ok);
    assert!(app.finish_close());
    assert_eq!(app.tab_titles(), vec!["p.ass", "s.ass", "r.ass"]);
    assert_eq!(app.current_tab(), Some(1));
}

// parity: SessionTabsTests::partialRestoreKeepsMissingEntriesVisible
#[test]
fn partial_restore_keeps_missing_entries_visible() {
    let home = TempDir::new("partial-home");
    let files = TempDir::new("partial-files");
    let d = files.path().to_string_lossy().replace('\\', "/");

    let first_ass = write_subtitles(&files.file("first.ass"), "first", 3);
    write_subtitles(&files.file("second.ass"), "second", 10);
    write_dummy_media(&files.file("first.wav"));

    let template =
        fs::read_to_string(session_fixture("partial-restore.kls")).expect("read fixture");
    let kls = files.file("partial.kls");
    fs::write(&kls, template.replace("@DIR@", &d)).expect("write partial.kls");
    let kls_before = fs::read(&kls).expect("read kls");
    let first_before = fs::read(&first_ass).expect("read first.ass");

    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(app.open_file(&write_subtitles(
        &files.file("open-before.ass"),
        "before",
        3
    )));
    assert!(load_session(&mut app, Some(&kls)));

    assert_eq!(app.session_restored_events(), &[4]);
    assert_eq!(
        app.tab_titles(),
        vec!["first.ass", "Untitled", "second.ass", "Untitled"]
    );
    assert_eq!(app.current_tab(), Some(3));
    assert!(!app.audio().has_audio());

    let unresolved = app.unresolved_restores();
    assert_eq!(unresolved.len(), 4);
    assert_eq!(unresolved[0].kind, RestoreKind::Subtitles);
    assert_eq!(unresolved[0].tab, Some(1));
    assert_eq!(
        unresolved[0].path.replace('\\', "/"),
        format!("{d}/missing.ass")
    );
    assert_eq!(unresolved[1].kind, RestoreKind::Video);
    assert_eq!(unresolved[2].kind, RestoreKind::Audio);
    assert_eq!(unresolved[3].kind, RestoreKind::Keyframes);
    assert_eq!(unresolved[3].tab, Some(2));

    let last = app.last_session_path().expect("last session");
    let written = read_session_file(&last);
    assert_eq!(written.tabs.len(), 4);
    assert_eq!(
        written.tabs[1].subtitles.replace('\\', "/"),
        format!("{d}/missing.ass")
    );
    assert_eq!(
        written.tabs[1].video.replace('\\', "/"),
        format!("{d}/missing.mkv")
    );
    assert_eq!(written.tabs[1].position, 2002);
    assert_eq!(
        written.tabs[1].audio.replace('\\', "/"),
        format!("{d}/missing.wav")
    );
    assert_eq!(
        written.tabs[2].keyframes.replace('\\', "/"),
        format!("{d}/missing_keyframes.txt")
    );
    assert_eq!(
        written.tabs[0].audio.replace('\\', "/"),
        format!("{d}/first.wav")
    );
    assert_eq!(written.tabs[0].active, 1);
    assert_eq!(written.tabs[2].active, 7);
    assert_eq!(fs::read(&kls).expect("read kls after"), kls_before);
    assert_eq!(
        fs::read(&first_ass).expect("read first after"),
        first_before
    );

    assert!(!app.retry_restore(1));
    write_subtitles(&files.file("missing.ass"), "found", 3);
    assert!(app.retry_restore(0));
    assert_eq!(
        app.tab_titles(),
        vec!["first.ass", "missing.ass", "second.ass", "Untitled"]
    );
    assert_eq!(app.current_tab(), Some(3));
    app.select_tab(1);
    assert_eq!(app.active_row(), Some(2));
    assert_eq!(app.unresolved_restores().len(), 3);

    assert!(app.remove_restore(1));
    assert_eq!(app.unresolved_restores().len(), 2);
    let written = read_session_file(&last);
    assert!(written.tabs[1].audio.is_empty());
    assert_eq!(
        written.tabs[1].subtitles.replace('\\', "/"),
        format!("{d}/missing.ass")
    );

    let other_kf = files.file("other_keyframes.txt");
    fs::write(&other_kf, "# keyframe format v1\nfps 0\n0\n24\n").expect("write kf");
    assert!(app.relink_restore(1, &other_kf));
    assert_eq!(app.unresolved_restores().len(), 1);
    let written = read_session_file(&last);
    assert_eq!(
        written.tabs[2].keyframes.replace('\\', "/"),
        other_kf.to_string_lossy().replace('\\', "/")
    );
}

// parity: SessionTabsTests::aTabsTimecodesFileComesBackWithTheSession
#[test]
fn a_tabs_timecodes_file_comes_back_with_the_session() {
    let home = TempDir::new("tc-home");
    let files = TempDir::new("tc-files");
    let timecodes = files.file("tenths.txt");
    fs::write(&timecodes, "# timecode format v2\n0\n100\n200\n").expect("write timecodes");
    let subtitles = write_subtitles(&files.file("timed.ass"), "timed", 3);

    {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert!(a.open_file(&subtitles));
        assert!(a.open_timecodes_file(&timecodes).is_ok());
        assert!(a.save_last_session(false));
        let written = read_session_file(&a.last_session_path().expect("last"));
        assert_eq!(
            written.tabs[0].timecodes.replace('\\', "/"),
            timecodes.to_string_lossy().replace('\\', "/")
        );
    }

    {
        let mut b = SessionTabsController::with_profile_folder(home.path());
        assert!(load_session(&mut b, None));
        assert_eq!(
            b.timecodes_file().replace('\\', "/"),
            timecodes.to_string_lossy().replace('\\', "/")
        );
        assert_eq!(b.video().ms_at(2), 200);
        assert!(b.exact_timebase());
    }

    let moved = files.file("moved.txt");
    fs::rename(&timecodes, &moved).expect("move timecodes");
    let mut c = SessionTabsController::with_profile_folder(home.path());
    assert!(load_session(&mut c, None));
    assert!(c.timecodes_file().is_empty());
    assert!(!c.video().replaced_frame_times);
    let unresolved = c.unresolved_restores();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].kind, RestoreKind::Timecodes);
    assert!(c.relink_restore(0, &moved));
    assert_eq!(
        c.timecodes_file().replace('\\', "/"),
        moved.to_string_lossy().replace('\\', "/")
    );
    assert!(c.video().replaced_frame_times);
}

// parity: SessionTabsTests::aLaterTabNeverInheritsAudio
#[test]
fn a_later_tab_never_inherits_audio() {
    let home = TempDir::new("no-inherit-home");
    let files = TempDir::new("no-inherit-files");
    let d = files.path().to_string_lossy().replace('\\', "/");

    write_subtitles(&files.file("one.ass"), "one", 3);
    write_subtitles(&files.file("two.ass"), "two", 3);
    write_subtitles(&files.file("three.ass"), "three", 3);
    write_subtitles(&files.file("four.ass"), "four", 3);
    let one_mka = write_dummy_media(&files.file("one.mka"));
    write_dummy_media(&files.file("three.mka"));
    let before = fs::read(&one_mka).expect("read one.mka");

    let mut legacy = Vec::from(b"\xEF\xBB\xBF".as_slice());
    legacy.extend_from_slice(
        format!(
            "[HikariSub v0.0.1]\r\n\
             Tab: 0\r\nVideo: \r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d}/one.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\nAudio: {d}/one.mka\r\n\
             Tab: 1\r\nVideo: \r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d}/two.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\n\
             Tab: 2\r\nVideo: \r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d}/three.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\nAudio: {d}/three.mka\r\n\
             Tab: 3\r\nVideo: \r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d}/four.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\nAudio: {d}/gone.mka\r\n"
        )
        .as_bytes(),
    );
    fs::write(home.file("LastSession.txt"), legacy).expect("write LastSession.txt");

    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(load_session(&mut app, None));
    assert_eq!(
        app.tab_titles(),
        vec!["one.ass", "two.ass", "three.ass", "four.ass"]
    );
    assert_eq!(app.current_tab(), Some(3));
    assert!(!app.audio().has_audio());
    assert_eq!(app.unresolved_restores().len(), 1);

    app.select_tab(0);
    assert!(app.audio().has_audio());
    assert!(app.audio().ready);
    assert_eq!(app.audio().path.replace('\\', "/"), format!("{d}/one.mka"));

    app.select_tab(1);
    assert!(!app.audio().has_audio());

    app.select_tab(2);
    assert_eq!(
        app.audio().path.replace('\\', "/"),
        format!("{d}/three.mka")
    );

    app.select_tab(1);
    assert!(!app.audio().has_audio());

    let written = read_session_file(&app.last_session_path().expect("last"));
    assert!(written.tabs[1].audio.is_empty());
    assert_eq!(
        written.tabs[0].audio.replace('\\', "/"),
        format!("{d}/one.mka")
    );
    assert_eq!(
        written.tabs[2].audio.replace('\\', "/"),
        format!("{d}/three.mka")
    );
    assert_eq!(fs::read(&one_mka).expect("read one.mka after"), before);
}

// parity: SessionTabsTests::eachTabKeepsItsVideoAndPosition
#[test]
fn each_tab_keeps_its_video_and_position() {
    let home = TempDir::new("video-pos-home");
    let files = TempDir::new("video-pos-files");
    let video = write_dummy_media(&files.file("cfr.mkv"));
    let video_str = video.to_string_lossy().into_owned();

    let ms = {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert!(a.open_file(&write_subtitles(&files.file("v1.ass"), "v1", 3)));
        assert!(a.open_video(&video_str));
        assert!(a.video().has_video());
        assert!(a.show_frame_at(12));
        assert_eq!(a.video().shown_frame, Some(12));
        let ms = a.video().ms_at(12);

        a.add_page(false);
        assert!(!a.video().has_video());
        a.end_session();
        let written = read_session_file(&a.last_session_path().expect("last"));
        assert!(written.closed);
        assert_eq!(written.tabs.len(), 2);
        assert_eq!(written.tabs[0].video, video_str);
        assert_eq!(written.tabs[0].position, ms);
        assert!(written.tabs[1].video.is_empty());

        a.change_tab(-1);
        assert!(a.finish_pending_video_open());
        assert!(a.video().has_video());
        assert_eq!(a.video().shown_frame, Some(12));
        ms
    };

    let mut b = SessionTabsController::with_profile_folder(home.path());
    assert_eq!(b.startup_session(), None);
    assert!(load_session(&mut b, None));
    assert_eq!(b.tabs().len(), 2);
    assert_eq!(b.current_tab(), Some(0));
    assert!(b.unresolved_restores().is_empty());
    assert!(b.finish_pending_video_open());
    assert!(b.video().has_video());
    assert_eq!(b.video().shown_frame, Some(12));
    assert_eq!(b.video().ms_at(12), ms);
}

// parity: SessionTabsTests::aDummyVideoRestoresWithItsSilence
#[test]
fn a_dummy_video_restores_with_its_silence() {
    let home = TempDir::new("dummy-home");
    let files = TempDir::new("dummy-files");
    let dummy = "?dummy:25.000000:50:320:240:47:163:254:";
    let silence = "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=88200";

    {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert!(a.open_file(&write_subtitles(&files.file("d1.ass"), "d1", 3)));
        assert!(a.open_video(dummy));
        assert!(a.video().has_video());
        assert!(a.audio().ready);
        assert_eq!(a.audio().path, silence);
        assert_eq!(a.audio().sample_count, 88_200);
        a.end_session();
        let written = read_session_file(&a.last_session_path().expect("last"));
        assert_eq!(written.tabs.len(), 1);
        assert_eq!(written.tabs[0].video, dummy);
        assert!(written.tabs[0].audio.is_empty());
    }

    {
        let mut b = SessionTabsController::with_profile_folder(home.path());
        assert!(load_session(&mut b, None));
        assert!(b.unresolved_restores().is_empty());
        assert!(b.video().has_video());
        assert!(b.video().dummy);
        assert!(b.audio().ready);
        assert_eq!(b.audio().path, silence);
        b.add_page(false);
        assert!(!b.audio().has_audio());
        b.change_tab(-1);
        assert!(b.video().has_video());
        assert!(b.audio().ready);
        assert_eq!(b.audio().path, silence);
    }

    let older = TempDir::new("dummy-older");
    let d = older.path().to_string_lossy().replace('\\', "/");
    write_subtitles(&older.file("old.ass"), "old", 3);
    let mut legacy = Vec::from(b"\xEF\xBB\xBF".as_slice());
    legacy.extend_from_slice(
        format!(
            "[HikariSub v0.0.1]\r\nTab: 0\r\nVideo: \r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d}/old.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\nAudio: dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000\r\n"
        )
        .as_bytes(),
    );
    fs::write(older.file("LastSession.txt"), legacy).expect("write older LastSession.txt");
    let mut c = SessionTabsController::with_profile_folder(older.path());
    assert!(load_session(&mut c, None));
    assert!(c.unresolved_restores().is_empty());
    assert!(c.audio().ready);
    assert_eq!(c.audio().sample_count, 396_900_000);

    let broken = TempDir::new("dummy-broken");
    let bd = broken.path().to_string_lossy().replace('\\', "/");
    write_subtitles(&broken.file("broken.ass"), "broken", 3);
    let mut broken_legacy = Vec::from(b"\xEF\xBB\xBF".as_slice());
    broken_legacy.extend_from_slice(
        format!(
            "[HikariSub v0.0.1]\r\nTab: 0\r\nVideo: ?garbage\r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {bd}/broken.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\n"
        )
        .as_bytes(),
    );
    fs::write(broken.file("LastSession.txt"), broken_legacy).expect("write broken LastSession.txt");
    let mut e = SessionTabsController::with_profile_folder(broken.path());
    assert!(load_session(&mut e, None));
    let unresolved = e.unresolved_restores();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].kind, RestoreKind::Video);
    assert_eq!(unresolved[0].path, "?garbage");
}

// parity: SessionTabsTests::loadingReviewsUnsavedWorkFirst
#[test]
fn loading_reviews_unsaved_work_first() {
    let home = TempDir::new("review-unsaved-home");
    let files = TempDir::new("review-unsaved-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    let session_ass = write_subtitles(&files.file("session.ass"), "s", 3);
    let kls = home.file("review.kls");
    fs::write(
        &kls,
        format!(
            "[HikariSub v0.0.1]\r\nTab: 0\r\nSubtitles: {}\r\n",
            session_ass.to_string_lossy()
        ),
    )
    .expect("write review.kls");

    assert!(app.open_file(&write_subtitles(&files.file("work.ass"), "w", 3)));
    edit_first_line(&mut app, "unsaved");
    app.add_page(false);

    let review = app.review_session(Some(&kls), &[]);
    assert!(review.ok);
    assert_eq!(review.rows.len(), 1);
    app.cancel_close();
    assert_eq!(app.tab_titles(), vec!["work.ass", "Untitled"]);

    assert!(load_session(&mut app, Some(&kls)));
    assert_eq!(app.tab_titles(), vec!["session.ass"]);
}

// parity: SessionTabsTests::staleStagedFilesAreReadAgain
#[test]
fn stale_staged_files_are_read_again() {
    let home = TempDir::new("stale-home");
    let files = TempDir::new("stale-files");
    let s1 = write_subtitles(&files.file("s1.ass"), "old", 1);
    let s2 = write_subtitles(&files.file("s2.ass"), "two", 1);
    let kls = files.file("stale.kls");
    fs::write(
        &kls,
        format!(
            "[HikariSub v0.0.1]\r\nTab: 0\r\nSubtitles: {}\r\nTab: 1\r\nSubtitles: {}\r\n",
            s1.to_string_lossy(),
            s2.to_string_lossy()
        ),
    )
    .expect("write stale.kls");

    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(app.open_file(&write_subtitles(&files.file("busy.ass"), "busy", 3)));
    edit_first_line(&mut app, "unsaved");

    let review = app.review_session(Some(&kls), &[]);
    assert_eq!(review.rows.len(), 1);
    write_subtitles(&s1, "new and longer", 2);
    fs::remove_file(&s2).expect("remove s2.ass");

    assert!(app.resolve_close(&[SessionCloseChoice::discard(review.rows[0].id)]));
    assert_eq!(app.tab_titles(), vec!["s1.ass", "Untitled"]);
    app.select_tab(0);
    let session = app.target_session().expect("target");
    assert_eq!(session.document().lines().count(), 2);
    let first_text =
        String::from_utf8_lossy(&session.document().lines().next().expect("line 0").text);
    assert_eq!(first_text, "new and longer 0");
    let unresolved = app.unresolved_restores();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].kind, RestoreKind::Subtitles);
}

// parity: SessionTabsTests::theSavedPositionWaitsForTheRestoredSeek
#[test]
fn the_saved_position_waits_for_the_restored_seek() {
    let home = TempDir::new("wait-seek-home");
    let files = TempDir::new("wait-seek-files");
    let subs = write_subtitles(&files.file("pos.ass"), "pos", 3);
    let video = write_dummy_media(&files.file("cfr.mkv"));
    let kls = files.file("pos.kls");
    fs::write(
        &kls,
        format!(
            "[HikariSub v0.0.1]\r\nTab: 0\r\nVideo: {}\r\nPosition: 2002\r\nSubtitles: {}\r\n",
            video.to_string_lossy(),
            subs.to_string_lossy()
        ),
    )
    .expect("write pos.kls");

    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(load_session(&mut app, Some(&kls)));
    let last = app.last_session_path().expect("last");
    assert_eq!(read_session_file(&last).tabs[0].position, 2002);

    assert_eq!(app.video().state, VideoLoadState::Opening);
    assert!(app.save_last_session(false));
    assert_eq!(read_session_file(&last).tabs[0].position, 2002);

    assert!(app.finish_pending_video_open());
    assert!(app.video().has_video());
    let shown = app.video().shown_frame.expect("shown frame");
    let shown_ms = app.video().ms_at(shown);
    assert!((shown_ms - 2002).abs() < 60);
    assert!(app.save_last_session(false));
    assert_eq!(read_session_file(&last).tabs[0].position, shown_ms);
}

// parity: SessionTabsTests::aTabsScrollSurvivesTheGridsReset
#[test]
fn a_tabs_scroll_survives_the_grids_reset() {
    let home = TempDir::new("scroll-home");
    let files = TempDir::new("scroll-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(app.open_file(&write_subtitles(&files.file("scroll1.ass"), "a", 9)));
    assert!(app.open_file(&write_subtitles(&files.file("scroll2.ass"), "b", 9)));

    app.select_tab(1);
    app.scroll_restored();
    app.set_target_scroll(2);

    app.select_tab(0);
    app.scroll_restored();
    app.set_target_scroll(5);

    app.select_tab(1);
    assert_eq!(app.tab_shown_events().last().copied(), Some(2));
    app.set_target_scroll(0);
    app.scroll_restored();

    app.select_tab(0);
    assert_eq!(app.tab_shown_events().last().copied(), Some(5));
    app.set_target_scroll(0);
    app.scroll_restored();

    assert!(app.save_last_session(false));
    let written = read_session_file(&app.last_session_path().expect("last"));
    assert_eq!(written.tabs[0].scroll, 5);
    assert_eq!(written.tabs[1].scroll, 2);
}

// parity: SessionTabsTests::corruptAndMissingSessionsChangeNothing
#[test]
fn corrupt_and_missing_sessions_change_nothing() {
    let home = TempDir::new("corrupt-home");
    let files = TempDir::new("corrupt-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(!app.review_session(None, &[]).ok);
    assert!(app.open_file(&write_subtitles(&files.file("keep.ass"), "k", 3)));

    let corrupt = app.review_session(Some(&session_fixture("corrupt.txt")), &[]);
    assert!(!corrupt.ok);
    assert_eq!(
        corrupt.problem.as_deref(),
        Some("corrupt.txt: Session file is corrupt.")
    );
    assert_eq!(app.tab_titles(), vec!["keep.ass"]);
}

// parity: SessionTabsTests::externalSessionsRoundTrip
#[test]
fn external_sessions_round_trip() {
    let home = TempDir::new("external-home");
    let files = TempDir::new("external-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    let k1 = write_subtitles(&files.file("k1.ass"), "k1", 3);
    let k2 = write_subtitles(&files.file("k2.ass"), "k2", 3);
    assert!(app.open_file(&k1));
    assert!(app.open_file(&k2));

    let line2 = app
        .target_session()
        .expect("target")
        .document()
        .lines()
        .nth(2)
        .expect("line 2")
        .id;
    app.select_line(line2);
    let current = app.current_tab().expect("current tab");

    let file = home.file("saved.hksession");
    assert!(app.save_session_to(&file, false).is_ok());
    let raw = fs::read_to_string(&file).expect("read saved.hksession");
    assert!(raw.starts_with('{'));
    let json: serde_json::Value = serde_json::from_str(&raw).expect("parse json");
    assert_eq!(json.get("version").and_then(|v| v.as_i64()), Some(1));
    assert!(json.get("closed").is_none());

    let saved = read_session_file(&file);
    assert_eq!(saved.tabs.len(), 2);
    assert_eq!(saved.active_tab, Some(current));
    assert_eq!(saved.tabs[current].active, 2);
    assert_eq!(saved.tabs[1].subtitles, k2.to_string_lossy());

    let before = fs::read(&file).expect("read before");
    app.add_page(false);
    assert!(load_session(&mut app, Some(&file)));
    assert_eq!(fs::read(&file).expect("read after"), before);
    assert!(app.last_session_path().expect("last").exists());
    assert_eq!(app.tab_titles(), vec!["k1.ass", "k2.ass"]);
    assert!(app.unresolved_restores().is_empty());
    assert_eq!(app.current_tab(), Some(current));
    assert_eq!(app.active_row(), Some(2));

    let kls = home.file("typed.kls");
    let hks = home.file("typed.hksession");
    assert!(app.save_session_to(&kls, false).is_ok());
    assert!(!kls.exists());
    assert_eq!(read_session_file(&hks).tabs.len(), 2);

    app.add_page(false);
    let typed_before = fs::read(&hks).expect("read hks");
    assert_eq!(
        app.save_session_to(&kls, false),
        Err(SaveSessionError::Exists)
    );
    assert_eq!(fs::read(&hks).expect("read hks unchanged"), typed_before);
    assert!(app.save_session_to(&kls, true).is_ok());
    assert_eq!(read_session_file(&hks).tabs.len(), 3);
}

// parity: SessionTabsTests::eachWindowKeepsItsTabsGeometryAndCurrentTab
#[test]
fn each_window_keeps_its_tabs_geometry_and_current_tab() {
    let bytes = fs::read(session_fixture("two-windows.json")).expect("read two-windows.json");
    let session = read_session(&bytes).expect("parse two-windows.json");
    assert_eq!(session.windows.len(), 2);
    assert_eq!(
        session.windows[0].geometry,
        Some(SessionGeometry {
            x: 40,
            y: 60,
            width: 1200,
            height: 800,
        })
    );
    assert!(!session.windows[0].maximized);
    assert_eq!(session.windows[0].current_tab, Some(0));
    assert_eq!(
        session.windows[1].geometry,
        Some(SessionGeometry {
            x: 3000,
            y: 100,
            width: 900,
            height: 700,
        })
    );
    assert!(session.windows[1].maximized);
    assert_eq!(session.windows[1].current_tab, Some(3));
    assert_eq!(session.active_tab, Some(3));
    let windows: Vec<usize> = session.tabs.iter().map(|t| t.window).collect();
    assert_eq!(windows, vec![0, 0, 1, 1]);

    let written = write_session_json(&session, Some(true));
    let again = read_session(written.as_bytes()).expect("round trip");
    assert_eq!(again.windows, session.windows);
    assert_eq!(again.tabs, session.tabs);
    assert_eq!(again.active_tab, session.active_tab);
}

// parity: SessionTabsTests::aReaderBeforeWindowsOpensOneWindowOnTheActiveTab
#[test]
fn a_reader_before_windows_opens_one_window_on_the_active_tab() {
    let raw = fs::read_to_string(session_fixture("two-windows.json")).expect("read fixture");
    let mut obj: serde_json::Value = serde_json::from_str(&raw).expect("parse json");
    if let Some(map) = obj.as_object_mut() {
        map.remove("windows");
        if let Some(tabs) = map.get_mut("tabs").and_then(|v| v.as_array_mut()) {
            for tab in tabs {
                if let Some(t) = tab.as_object_mut() {
                    t.remove("window");
                    t.remove("current");
                }
            }
        }
    }
    let bytes = serde_json::to_vec(&obj).expect("serialize");
    let session = read_session(&bytes).expect("read without windows");
    assert!(session.windows.is_empty());
    assert_eq!(session.tabs.len(), 4);
    for tab in &session.tabs {
        assert_eq!(tab.window, 0);
    }
    assert_eq!(session.active_tab, Some(3));
    assert_eq!(session.tabs[3].subtitles, "d.ass");
    assert_eq!(session.tabs[3].active, 2);
}

// parity: SessionTabsTests::aWindowKeepsTheKeysThisBuildDoesNotKnow
#[test]
fn a_window_keeps_the_keys_this_build_does_not_know() {
    let raw = br#"{"version": 1, "windows": [{"x": 1, "y": 2, "width": 300, "height": 200, "explorer": "/p", "pinned": {"a": [1]}}], "tabs": [{"subtitles": "a.ass"}]}"#;
    let session = read_session(raw).expect("parse");
    assert_eq!(session.windows.len(), 1);
    assert_eq!(
        session.windows[0].unknown,
        r#"{"explorer":"/p","pinned":{"a":[1]}}"#
    );
    let written = write_session_json(&session, None);
    let parsed_json: serde_json::Value = serde_json::from_str(&written).expect("parse written");
    let win0 = &parsed_json["windows"][0];
    assert_eq!(win0["explorer"], "/p");
    assert_eq!(win0["width"], 300);
    let again = read_session(written.as_bytes()).expect("round trip");
    assert_eq!(again.windows, session.windows);

    let home = TempDir::new("unknown-home");
    let files = TempDir::new("unknown-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    let p1 = write_subtitles(&files.file("p1.ass"), "p1", 3);
    let future = home.file("future.hksession");
    let future_json = serde_json::json!({
        "version": 1,
        "windows": [{ "explorer": "/p" }],
        "tabs": [{ "subtitles": p1.to_string_lossy() }]
    });
    fs::write(&future, serde_json::to_string(&future_json).expect("json")).expect("write future");
    assert!(load_session(&mut app, Some(&future)));
    assert_eq!(app.tab_titles(), vec!["p1.ass"]);

    let saved = home.file("saved.hksession");
    assert!(app.save_session_to(&saved, false).is_ok());
    let saved_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&saved).expect("read saved")).expect("parse");
    assert_eq!(saved_json["windows"].as_array().map(Vec::len), Some(1));
    assert_eq!(saved_json["windows"][0]["explorer"], "/p");
}

// parity: SessionTabsTests::aWindowKeepsItsSideBars
#[test]
fn a_window_keeps_its_side_bars() {
    let mut bars = default_side_bars(SideBarStart { project: true });
    bars = moved(bars, "Agent", SideBarId::Second, 1);
    bars = toggled(bars, SideBarId::First);
    let session = SessionDocument {
        header: String::from("HikariSub"),
        closed: true,
        tabs: vec![SessionTabRecord::default()],
        active_tab: None,
        windows: vec![SessionWindow {
            side_bars: Some(bars.clone()),
            ..SessionWindow::default()
        }],
    };
    let written = write_session_json(&session, None);
    let parsed: serde_json::Value = serde_json::from_str(&written).expect("parse json");
    assert_eq!(parsed["windows"][0]["sideBars"]["second"]["shown"], "Agent");

    let again = read_session(written.as_bytes()).expect("round trip");
    assert_eq!(again.windows[0].side_bars, Some(bars));
    assert!(again.windows[0].unknown.is_empty());

    let broken = read_session(
        br#"{"version": 1, "windows": [{"width": 300, "sideBars": {"first": {"panels": "Agent"}}}], "tabs": [{"subtitles": "a.ass"}]}"#,
    )
    .expect("broken sideBars still parses");
    assert!(broken.windows[0].side_bars.is_none());
    assert_eq!(broken.tabs.len(), 1);

    let none = read_session(br#"{"version": 1, "windows": [{}], "tabs": []}"#).expect("empty win");
    assert!(none.windows[0].side_bars.is_none());
}

// parity: SessionTabsTests::sideBarsGoToTheSettingsAtOnceAndToTheSessionWithIt
#[test]
fn side_bars_go_to_the_settings_at_once_and_to_the_session_with_it() {
    let home = TempDir::new("sidebars-home");
    let files = TempDir::new("sidebars-files");
    let bars = moved(
        default_side_bars(SideBarStart::default()),
        "Agent",
        SideBarId::Second,
        0,
    );
    let json = side_bars_json(&bars);

    {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert!(a.side_bars(0).is_empty());
        assert!(a.open_file(&write_subtitles(&files.file("s1.ass"), "s1", 3)));
        assert!(a.set_side_bars(0, &json));
        assert_eq!(a.side_bars(0), json);
        assert_eq!(a.settings_text("workspace.sideBars"), json);
        assert!(!a.set_side_bars(0, "not json"));
        assert_eq!(a.side_bars(0), json);
        a.end_session();
        assert_eq!(
            read_session_file(&a.last_session_path().expect("last")).windows[0].side_bars,
            Some(bars.clone())
        );
    }

    let mut b = SessionTabsController::with_profile_folder(home.path());
    assert_eq!(b.side_bars(0), json);
    let other = toggled(bars, SideBarId::First);
    let other_json = side_bars_json(&other);
    fs::remove_file(b.last_session_path().expect("last")).expect("remove last session");
    assert!(b.set_side_bars(3, &other_json));
    assert_eq!(b.side_bars(7), other_json);
}

// parity: SessionTabsTests::brokenWindowsAreNamed
#[test]
fn broken_windows_are_named() {
    let cases = [
        (
            r#"{"version": 1, "windows": {}, "tabs": []}"#,
            "“windows” is not a list.",
        ),
        (
            r#"{"version": 1, "windows": [3], "tabs": []}"#,
            "Window 1 is not an object.",
        ),
        (
            r#"{"version": 1, "windows": [{}, {"x": "left"}], "tabs": []}"#,
            "Window 2: “x” has the wrong type.",
        ),
        (
            r#"{"version": 1, "windows": [{"maximized": 1}], "tabs": []}"#,
            "Window 1: “maximized” has the wrong type.",
        ),
        (
            r#"{"version": 1, "windows": [{}], "tabs": [{"window": -1}]}"#,
            "Tab 1: “window” has the wrong type.",
        ),
        (
            r#"{"version": 1, "windows": [{}], "tabs": [{"current": "yes"}]}"#,
            "Tab 1: “current” has the wrong type.",
        ),
    ];
    for (text, expected) in cases {
        let err = read_session(text.as_bytes()).expect_err(text);
        assert_eq!(err.message, expected);
    }

    let partial = read_session(
        br#"{"version": 1, "windows": [{"x": 5, "width": 300}], "tabs": [{"window": 4, "current": true}]}"#,
    )
    .expect("partial");
    assert_eq!(partial.windows.len(), 1);
    assert!(partial.windows[0].geometry.is_none());
    assert!(partial.windows[0].current_tab.is_none());
    assert_eq!(partial.tabs[0].window, 0);
}

// parity: SessionTabsTests::filesOnOtherComputersWaitForTheUser
#[test]
fn files_on_other_computers_wait_for_the_user() {
    let home = TempDir::new("network-home");
    let files = TempDir::new("network-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(app.open_file(&write_subtitles(&files.file("here.ass"), "here", 3)));

    let share = SessionTabRecord {
        subtitles: String::from(r"\\nas\subs\x.ass"),
        ..SessionTabRecord::default()
    };
    let media = SessionTabRecord {
        video: String::from("//media-box/v/x.mkv"),
        subtitles: String::from(r"\\NAS\subs\y.ass"),
        ..SessionTabRecord::default()
    };
    let local = SessionTabRecord {
        subtitles: String::from(r"\\?\C:\subs\z.ass"),
        video: String::from(r"\\.\d:\v.mkv"),
        ..SessionTabRecord::default()
    };
    let device = SessionTabRecord {
        subtitles: String::from(r"\\?\UNC\far\s\a.ass"),
        audio: String::from(r"\\.\GLOBALROOT\Device\Mup\mup\s\b.wav"),
        keyframes: String::from(r"\\\odd\k.txt"),
        ..SessionTabRecord::default()
    };

    let file = home.file("shared.hksession");
    let session = SessionDocument {
        header: String::from("HikariSub"),
        closed: true,
        tabs: vec![share.clone(), media, local, device.clone()],
        active_tab: None,
        windows: Vec::new(),
    };
    let original = write_session_json(&session, None);
    fs::write(&file, &original).expect("write shared.hksession");

    let review = app.review_session(Some(&file), &[]);
    assert!(!review.ok);
    assert_eq!(
        review.network_hosts,
        vec![
            String::from("nas"),
            String::from("media-box"),
            String::from("far"),
            device.audio.clone(),
            device.keyframes.clone(),
        ]
    );
    assert_eq!(app.tab_titles(), vec!["here.ass"]);

    let asked = review.network_hosts.clone();
    assert!(!app.review_session(Some(&file), &[String::from("nas")]).ok);

    let other = SessionTabRecord {
        subtitles: String::from(r"\\elsewhere\s\x.ass"),
        ..SessionTabRecord::default()
    };
    let changed = SessionDocument {
        header: String::from("HikariSub"),
        closed: true,
        tabs: vec![share, other],
        active_tab: None,
        windows: Vec::new(),
    };
    fs::write(&file, write_session_json(&changed, None)).expect("rewrite shared");
    let review = app.review_session(Some(&file), &asked);
    assert!(!review.ok);
    assert_eq!(review.network_hosts, vec!["nas", "elsewhere"]);
    assert_eq!(app.tab_titles(), vec!["here.ass"]);

    fs::write(&file, &original).expect("restore original");
    let review = app.review_session(Some(&file), &asked);
    assert!(review.ok);
    assert!(review.rows.is_empty());
    assert!(app.finish_close());
    assert_eq!(app.tabs().len(), 4);
    assert!(app.review_session(None, &[]).ok);
}

// parity: SessionTabsTests::aLegacyKlsStillLoads
#[test]
fn a_legacy_kls_still_loads() {
    let home = TempDir::new("kls-home");
    let files = TempDir::new("kls-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    let l1 = write_subtitles(&files.file("l1.ass"), "l1", 3);
    let l2 = write_subtitles(&files.file("l2.ass"), "l2", 3);
    let first = SessionTab {
        subtitles: l1.to_string_lossy().into_owned(),
        active: 1,
        ..SessionTab::default()
    };
    let second = SessionTab {
        subtitles: l2.to_string_lossy().into_owned(),
        ..SessionTab::default()
    };
    let kls = home.file("legacy.kls");
    fs::write(
        &kls,
        write_legacy_session("HikariSub v0.0.2", false, &[first, second]),
    )
    .expect("write legacy.kls");
    let before = fs::read(&kls).expect("read kls");

    assert!(load_session(&mut app, Some(&kls)));
    assert_eq!(app.tab_titles(), vec!["l1.ass", "l2.ass"]);
    assert_eq!(app.current_tab(), Some(1));
    app.select_tab(0);
    assert_eq!(app.active_row(), Some(1));
    assert_eq!(fs::read(&kls).expect("read kls after"), before);
    assert!(
        fs::read_to_string(app.last_session_path().expect("last"))
            .expect("read last")
            .starts_with('{')
    );

    let dropped = app.open_dropped(std::slice::from_ref(&kls));
    assert_eq!(dropped.kind, SessionDropKind::Session);
    assert_eq!(dropped.path, Some(kls.clone()));

    app.open_dropped(&[kls, l1]);
    assert_eq!(app.tab_titles(), vec!["l1.ass", "l2.ass", "l1.ass"]);
}

// parity: SessionTabsTests::lastSessionTxtConvertsOnce
#[test]
fn last_session_txt_converts_once() {
    let home = TempDir::new("convert-once-home");
    let files = TempDir::new("convert-once-files");
    let c1 = write_subtitles(&files.file("c1.ass"), "c1", 3);
    let tab = SessionTab {
        subtitles: c1.to_string_lossy().into_owned(),
        scroll: 2,
        ..SessionTab::default()
    };
    let legacy = write_legacy_session("HikariSub v0.0.2", false, &[tab]).into_bytes();
    fs::write(home.file("LastSession.txt"), &legacy).expect("write LastSession.txt");

    {
        let a = SessionTabsController::with_profile_folder(home.path());
        assert!(!home.file("LastSession.txt").exists());
        assert_eq!(
            fs::read(home.file("LastSession.txt.old")).expect("read .old"),
            legacy
        );
        let last = a.last_session_path().expect("last");
        assert_eq!(last, home.file("last-session.json"));
        let converted = read_session_file(&last);
        assert!(!converted.closed);
        assert_eq!(converted.tabs.len(), 1);
        assert_eq!(converted.tabs[0].subtitles, c1.to_string_lossy());
        assert_eq!(converted.tabs[0].scroll, 2);
        assert_eq!(converted.active_tab, Some(0));
        assert_eq!(a.startup_session(), Some(StartupPrompt::Crash));
        assert_eq!(a.startup_offer_names(), vec!["c1.ass"]);
    }

    fs::write(home.file("LastSession.txt"), &legacy).expect("re-write LastSession.txt");
    {
        let b = SessionTabsController::with_profile_folder(home.path());
        assert!(home.file("LastSession.txt").exists());
        assert!(read_session_file(&b.last_session_path().expect("last")).closed);
    }

    let corrupt = TempDir::new("convert-once-corrupt");
    fs::copy(
        session_fixture("corrupt.txt"),
        corrupt.file("LastSession.txt"),
    )
    .expect("copy corrupt");
    let c = SessionTabsController::with_profile_folder(corrupt.path());
    assert!(corrupt.file("LastSession.txt.old").exists());
    assert!(!c.last_session_path().expect("last").exists());
    assert!(
        c.log_history()
            .contains("LastSession.txt: Session file is corrupt")
    );
    assert_eq!(c.startup_session(), None);
}

// parity: SessionTabsTests::aBrokenLastSessionIsKept
#[test]
fn a_broken_last_session_is_kept() {
    let home = TempDir::new("broken-last-home");
    let files = TempDir::new("broken-last-files");
    let broken = "{\n  \"version\": 1,\n  \"tabs\": [ oops ]\n}\n";
    let last = home.file("last-session.json");
    let kept = home.file("last-session.json.broken");
    fs::write(&last, broken).expect("write broken");

    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(!last.exists());
    assert_eq!(fs::read_to_string(&kept).expect("read .broken"), broken);
    assert!(a.log_history().contains("last-session.json, line 3: "));
    assert!(
        a.log_history()
            .contains("It was kept as last-session.json.broken; no tabs were restored.")
    );
    assert_eq!(a.startup_session(), None);
    assert_eq!(a.startup_offer(), None);
    assert!(a.startup_offer_names().is_empty());

    assert!(a.open_file(&write_subtitles(&files.file("after.ass"), "after", 3)));
    assert_eq!(read_session_file(&last).tabs.len(), 1);
    assert_eq!(fs::read_to_string(&kept).expect("kept unchanged"), broken);

    fs::write(&last, r#"{"version": 2, "tabs": []}"#).expect("write v2");
    assert!(!a.review_session(None, &[]).ok);
    assert!(home.file("last-session.json.broken-2").exists());
    assert!(a.log_history().contains(
        "last-session.json: It is version 2, newer than this HikariSub reads (1). It was kept as last-session.json.broken-2; no tabs were restored."
    ));

    fs::write(&last, r#"{"version": 1, "tabs": [{"position": "soon"}]}"#).expect("write bad pos");
    assert!(!a.review_session(None, &[]).ok);
    assert!(
        a.log_history()
            .contains("Tab 1: “position” has the wrong type.")
    );

    fs::write(&last, r#"{"version": 1, "closed": "false", "tabs": []}"#).expect("write bad closed");
    assert!(!a.review_session(None, &[]).ok);
    assert!(a.log_history().contains("“closed” is not true or false"));
}

// parity: SessionTabsTests::anUnreadableLastSessionStaysAsItIs
#[test]
fn an_unreadable_last_session_stays_as_it_is() {
    let folder = TempDir::new("unreadable-dir");
    let files = TempDir::new("unreadable-files");
    fs::create_dir(folder.file("last-session.json")).expect("create dir named last-session.json");
    {
        let mut a = SessionTabsController::with_profile_folder(folder.path());
        assert!(a.log_history().contains(
            "last-session.json: It could not be read. No tabs were restored, and HikariSub will not write over it."
        ));
        assert_eq!(a.startup_offer(), None);
        assert!(a.open_file(&write_subtitles(&files.file("folder.ass"), "folder", 3)));
        assert!(!a.save_last_session(false));
    }
    assert!(folder.file("last-session.json").is_dir());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let home = TempDir::new("unreadable-chmod");
        let file = home.file("last-session.json");
        let legacy = home.file("LastSession.txt");
        fs::write(&file, r#"{"version": 1, "tabs": []}"#).expect("write json");
        fs::write(&legacy, legacy_session_bytes()).expect("write legacy");
        let _ = fs::set_permissions(&file, fs::Permissions::from_mode(0o000));
        let _ = fs::set_permissions(&legacy, fs::Permissions::from_mode(0o000));
        if fs::File::open(&file).is_err() && fs::File::open(&legacy).is_err() {
            {
                let mut a = SessionTabsController::with_profile_folder(home.path());
                assert!(
                    a.log_history()
                        .contains("last-session.json: It could not be read.")
                );
                assert!(a.open_file(&write_subtitles(
                    &files.file("unreadable.ass"),
                    "unreadable",
                    3
                )));
                assert!(!a.save_last_session(false));
            }
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("restore perms");
            assert_eq!(
                fs::read_to_string(&file).expect("read json"),
                r#"{"version": 1, "tabs": []}"#
            );

            fs::remove_file(&file).expect("remove json");
            {
                let a = SessionTabsController::with_profile_folder(home.path());
                assert!(!file.exists());
                assert!(!home.file("LastSession.txt.old").exists());
                drop(a);
            }
            assert!(file.exists());
            fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600))
                .expect("restore legacy perms");
            assert_eq!(
                fs::read(&legacy).expect("read legacy"),
                legacy_session_bytes()
            );
        } else {
            let _ = fs::set_permissions(&file, fs::Permissions::from_mode(0o600));
            let _ = fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600));
        }
    }
}

// parity: SessionTabsTests::lastSessionKeepsItsPermissions
#[test]
fn last_session_keeps_its_permissions() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let home = TempDir::new("perms-home");
        let files = TempDir::new("perms-files");
        let legacy = home.file("LastSession.txt");
        fs::write(&legacy, legacy_session_bytes()).expect("write legacy");
        fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600)).expect("chmod 600");

        let mut a = SessionTabsController::with_profile_folder(home.path());
        let last = a.last_session_path().expect("last");
        assert!(last.exists());
        assert_eq!(
            fs::metadata(&last).expect("meta").permissions().mode() & 0o777,
            0o600
        );

        assert!(a.open_file(&write_subtitles(&files.file("private.ass"), "private", 3)));
        assert!(a.save_last_session(false));
        assert_eq!(read_session_file(&last).tabs.len(), 1);
        assert_eq!(
            fs::metadata(&last).expect("meta2").permissions().mode() & 0o777,
            0o600
        );
    }
}

// parity: SessionTabsTests::twoProgramsShareTheLastSession
#[test]
fn two_programs_share_the_last_session() {
    let home = TempDir::new("share-home");
    let files = TempDir::new("share-files");
    let legacy = home.file("LastSession.txt");
    fs::write(&legacy, legacy_session_bytes()).expect("write legacy");

    let lock = LastSessionLock::try_lock(home.path())
        .expect("lock call")
        .expect("acquired lock");
    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(legacy.exists());
    assert!(!a.last_session_path().expect("last").exists());
    drop(lock);

    let mut b = SessionTabsController::with_profile_folder(home.path());
    assert!(home.file("LastSession.txt.old").exists());
    assert_eq!(
        read_session_file(&b.last_session_path().expect("last"))
            .tabs
            .len(),
        1
    );

    assert!(a.open_file(&write_subtitles(&files.file("first.ass"), "first", 3)));
    assert!(b.open_file(&write_subtitles(&files.file("second.ass"), "second", 3)));
    assert!(a.save_last_session(false));
    assert!(b.save_last_session(false));

    let session = read_session_file(&a.last_session_path().expect("last"));
    assert_eq!(session.tabs.len(), 1);
    assert!(session.tabs[0].subtitles.ends_with("second.ass"));

    let leftovers: Vec<_> = fs::read_dir(home.path())
        .expect("read dir")
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.contains(".hikari-tmp-")
        })
        .collect();
    assert!(leftovers.is_empty());
}

// parity: SessionTabsTests::aBrokenSessionFileIsLeftAlone
#[test]
fn a_broken_session_file_is_left_alone() {
    let home = TempDir::new("broken-ext-home");
    let files = TempDir::new("broken-ext-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(app.open_file(&write_subtitles(&files.file("stay.ass"), "stay", 3)));

    let file = home.file("broken.hksession");
    fs::write(&file, "{\"version\": 1,\n\"tabs\": [}").expect("write broken");
    let before = fs::read(&file).expect("read before");

    let review = app.review_session(Some(&file), &[]);
    assert!(!review.ok);
    assert!(
        review
            .problem
            .as_deref()
            .is_some_and(|p| p.starts_with("broken.hksession, line 2: "))
    );
    assert_eq!(fs::read(&file).expect("read after"), before);
    assert!(!home.file("broken.hksession.broken").exists());
    assert_eq!(app.tab_titles(), vec!["stay.ass"]);
}

// parity: SessionTabsTests::eachTabsArrangementGoesWithTheSession
#[test]
fn each_tabs_arrangement_goes_with_the_session() {
    let home = TempDir::new("arrangement-home");
    let files = TempDir::new("arrangement-files");
    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(app.open_file(&write_subtitles(&files.file("plain.ass"), "plain", 3)));

    let tl = files.file("tl.ass");
    fs::write(
        &tl,
        "[Script Info]\nTLMode: Yes\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line\n",
    )
    .expect("write tl.ass");
    app.add_page(false);
    assert!(app.open_file(&tl));

    let last = app.last_session_path().expect("last");
    let saved = read_session_file(&last);
    assert_eq!(saved.tabs.len(), 2);
    assert!(saved.tabs[0].layout.is_empty());
    let translation = TabArrangement::parse(&saved.tabs[1].layout).expect("translation layout");
    assert_eq!(translation.preset, "Translation");
    assert!(translation.payload.is_empty());

    let typesetting = TabArrangement::new("Typesetting").serialise();
    let legacy_tabs = vec![
        SessionTab {
            subtitles: saved.tabs[0].subtitles.clone(),
            layout: typesetting.clone(),
            ..SessionTab::default()
        },
        SessionTab {
            subtitles: saved.tabs[1].subtitles.clone(),
            layout: String::from("{not a layout"),
            ..SessionTab::default()
        },
    ];
    let kls = home.file("layouts.kls");
    fs::write(
        &kls,
        write_legacy_session("HikariSub v1", false, &legacy_tabs),
    )
    .expect("write layouts.kls");
    assert!(load_session(&mut app, Some(&kls)));
    assert!(app.layout_notice().contains("tl.ass"));

    let again = read_session_file(&last);
    assert_eq!(again.tabs.len(), 2);
    assert_eq!(again.tabs[0].layout, typesetting);
    let fallback = TabArrangement::parse(&again.tabs[1].layout).expect("fallback layout");
    assert_eq!(fallback.preset, "Editing");
}

// parity: SessionTabsTests::startupChoicesFollowLegacy
#[test]
fn startup_choices_follow_legacy() {
    let home = TempDir::new("startup-home");
    let files = TempDir::new("startup-files");
    {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert_eq!(a.startup_session(), None);
        assert!(a.open_file(&write_subtitles(&files.file("crash.ass"), "c", 3)));
        assert!(a.last_session_crashed());
        assert_eq!(a.startup_session(), Some(StartupPrompt::Crash));
        a.set_session_restore(1);
        assert_eq!(a.startup_session(), Some(StartupPrompt::Ask));
        a.set_session_restore(2);
        assert_eq!(a.startup_session(), Some(StartupPrompt::Load));
        a.set_started_with_paths(true);
        assert_eq!(a.startup_session(), None);
        a.set_session_restore(0);
    }

    let b = SessionTabsController::with_profile_folder(home.path());
    assert!(!b.last_session_crashed());
    assert_eq!(b.startup_session(), None);
    assert_eq!(b.session_restore(), 0);
}

// parity: SessionTabsTests::theLastSessionIsSummarisedForTheHomePage
#[test]
fn the_last_session_is_summarised_for_the_home_page() {
    let home = TempDir::new("summary-home");
    let files = TempDir::new("summary-files");
    let cfr = write_dummy_media(&files.file("cfr.mkv"));
    {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert!(a.last_session_summary_names().is_empty());
        assert!(a.open_file(&write_subtitles(&files.file("s1.ass"), "s1", 3)));
        a.add_page(false);
        assert!(a.open_video(&cfr.to_string_lossy()));
        a.add_page(false);
    }

    let mut b = SessionTabsController::with_profile_folder(home.path());
    assert_eq!(b.last_session_summary_names(), vec!["s1.ass", "cfr.mkv"]);
    assert!(load_session(&mut b, None));
    assert!(b.review_close_all().is_empty());
    assert!(b.finish_close());
    assert!(b.tabs().is_empty());
    assert_eq!(b.last_session_summary_names(), vec!["s1.ass", "cfr.mkv"]);

    let dummy = SessionTabRecord {
        video: String::from("?dummy:23.976000:40000:1280:720:47:163:254:"),
        ..SessionTabRecord::default()
    };
    let session = SessionDocument {
        header: String::from("HikariSub"),
        closed: true,
        tabs: vec![dummy],
        active_tab: None,
        windows: Vec::new(),
    };
    fs::write(
        b.last_session_path().expect("last"),
        write_session_json(&session, Some(true)),
    )
    .expect("write dummy-only session");
    assert!(b.last_session_summary_names().is_empty());
}

// parity: SessionTabsTests::closingTheLastTabLeavesAnEmptySession
#[test]
fn closing_the_last_tab_leaves_an_empty_session() {
    let home = TempDir::new("close-last-home");
    let files = TempDir::new("close-last-files");
    write_two_window_session(&home, &files, true);

    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(a.open_file(&write_subtitles(&files.file("closed-last.ass"), "c", 3)));
    let last = a.last_session_path().expect("last");
    assert_eq!(read_session_file(&last).tabs.len(), 1);
    assert!(a.review_close_tab(0).is_empty());
    assert!(a.finish_close());
    assert!(a.tabs().is_empty());
    assert!(read_session_file(&last).tabs.is_empty());
    assert!(a.last_session_summary_names().is_empty());
}

// parity: SessionTabsTests::closingARestoredSessionLeavesAnEmptySession
#[test]
fn closing_a_restored_session_leaves_an_empty_session() {
    let home = TempDir::new("close-restored-home");
    let files = TempDir::new("close-restored-files");
    write_two_window_session(&home, &files, true);

    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(load_session(&mut a, None));
    assert_eq!(a.workspace().all_tabs().len(), 2);
    for win in [0, 1] {
        a.activate_window(win);
        while !a.tabs().is_empty() {
            assert!(a.review_close_tab(0).is_empty());
            assert!(a.finish_close());
        }
    }
    assert!(a.workspace().all_tabs().is_empty());
    let last = a.last_session_path().expect("last");
    assert!(read_session_file(&last).tabs.is_empty());
}

// parity: SessionTabsTests::savesFromHomeKeepTheStoredDocumentsOfEveryWindow
#[test]
fn saves_from_home_keep_the_stored_documents_of_every_window() {
    let home = TempDir::new("home-save-home");
    let files = TempDir::new("home-save-files");
    write_two_window_session(&home, &files, true);

    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(a.tabs().is_empty());
    assert!(a.save_last_session(false));
    let kept = read_session_file(&a.last_session_path().expect("last"));
    assert_eq!(kept.tabs.len(), 2);
    assert_eq!(kept.tabs[1].window, 1);
    assert_eq!(kept.active_tab, Some(1));
    assert_eq!(kept.windows.len(), 2);
    assert_eq!(kept.windows[1].current_tab, Some(1));
    assert_eq!(
        kept.windows[1].geometry,
        Some(SessionGeometry {
            x: 900,
            y: 20,
            width: 640,
            height: 480,
        })
    );
    assert_eq!(kept.windows[1].unknown, r#"{"future":1}"#);
    assert_eq!(
        a.last_session_summary_names(),
        vec!["kept-a.ass", "kept-b.ass"]
    );
}

// parity: SessionTabsTests::quittingFromHomeKeepsTheDocumentsAndEndsACrashedSession
#[test]
fn quitting_from_home_keeps_the_documents_and_ends_a_crashed_session() {
    let home = TempDir::new("quit-home-home");
    let files = TempDir::new("quit-home-files");
    write_two_window_session(&home, &files, false);

    {
        let a = SessionTabsController::with_profile_folder(home.path());
        assert_eq!(a.startup_session(), Some(StartupPrompt::Crash));
        assert!(a.last_session_crashed());
    }

    let kept = read_session_file(&home.file("last-session.json"));
    assert_eq!(kept.tabs.len(), 2);
    assert!(kept.closed);

    let b = SessionTabsController::with_profile_folder(home.path());
    assert!(!b.last_session_crashed());
    assert_eq!(
        b.last_session_summary_names(),
        vec!["kept-a.ass", "kept-b.ass"]
    );
}

// parity: SessionTabsTests::savingASessionFileWithNoDocumentsStillWritesIt
#[test]
fn saving_a_session_file_with_no_documents_still_writes_it() {
    let home = TempDir::new("save-empty-home");
    let files = TempDir::new("save-empty-files");
    write_two_window_session(&home, &files, true);

    let mut a = SessionTabsController::with_profile_folder(home.path());
    let file = home.file("empty.hksession");
    assert!(a.save_session_to(&file, false).is_ok());
    assert!(file.exists());
    assert!(read_session_file(&file).tabs.is_empty());
}

// parity: SessionTabsTests::removingAMissingFileKeepsItsRestoredTab
#[test]
fn removing_a_missing_file_keeps_its_restored_tab() {
    let home = TempDir::new("remove-missing-home");
    let files = TempDir::new("remove-missing-files");
    let gone = SessionTabRecord {
        subtitles: files.file("never-there.ass").to_string_lossy().into_owned(),
        ..SessionTabRecord::default()
    };
    let session = SessionDocument {
        header: String::from("HikariSub"),
        closed: true,
        tabs: vec![gone],
        active_tab: None,
        windows: Vec::new(),
    };
    fs::write(
        home.file("last-session.json"),
        write_session_json(&session, Some(true)),
    )
    .expect("write last session");

    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(load_session(&mut a, None));
    assert_eq!(a.unresolved_restores().len(), 1);
    assert!(a.remove_restore(0));
    assert!(a.unresolved_restores().is_empty());

    let kept = read_session_file(&a.last_session_path().expect("last"));
    assert_eq!(kept.tabs.len(), 1);
    assert!(kept.tabs[0].subtitles.is_empty());
}

// parity: SessionTabsTests::recentFilesKeepTheirTimesAndMissingEntries
#[test]
fn recent_files_keep_their_times_and_missing_entries() {
    let home = TempDir::new("recent-times-home");
    let files = TempDir::new("recent-times-files");
    let kept = write_subtitles(&files.file("recent-kept.ass"), "k", 3);
    let gone = write_subtitles(&files.file("recent-gone.ass"), "g", 3);
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("epoch")
        .as_millis() as i64
        - 1000;

    {
        let mut a = SessionTabsController::with_profile_folder(home.path());
        assert!(a.open_file(&gone));
        assert!(a.open_file(&kept));
    }

    fs::remove_file(&gone).expect("remove gone");
    let mut b = SessionTabsController::with_profile_folder(home.path());
    let rows = b.home_recent();
    assert_eq!(rows.len(), 2);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("epoch")
        .as_millis() as i64;
    assert_eq!(rows[0].path, kept);
    assert_eq!(rows[0].name, "recent-kept.ass");
    assert_eq!(rows[0].folder, files.path());
    assert!(!rows[0].missing);
    let first_opened = rows[0].opened_ms.expect("opened ms");
    assert!(first_opened >= before && first_opened <= now);
    assert!(rows[1].missing);
    assert!(rows[1].opened_ms.is_some());

    let menu = b.recent_subtitles();
    assert_eq!(menu.len(), 1);
    assert_eq!(menu[0].label, "1 recent-kept.ass");
    assert_eq!(b.home_recent().len(), 2);

    let before_changes = b.recent_change_count();
    assert!(b.remove_missing_recent());
    assert_eq!(b.recent_change_count(), before_changes + 1);
    assert_eq!(b.home_recent().len(), 1);

    assert!(b.remove_recent(&kept));
    assert!(b.home_recent().is_empty());
    assert_eq!(b.recent_change_count(), before_changes + 2);
}

// parity: SessionTabsTests::savingKeepsTheRecentOpenedTime
#[test]
fn saving_keeps_the_recent_opened_time() {
    let home = TempDir::new("recent-save-home");
    let files = TempDir::new("recent-save-files");
    let file = write_subtitles(&files.file("recent-saved.ass"), "s", 3);
    let copy = files.file("recent-saved-copy.ass");

    let mut a = SessionTabsController::with_profile_folder(home.path());
    assert!(a.open_file(&file));
    let opened = a.home_recent()[0].opened_ms.expect("opened ms");
    thread::sleep(Duration::from_millis(25));

    let changes_before = a.recent_change_count();
    assert!(a.save_as(&file));
    assert_eq!(a.recent_change_count(), changes_before + 1);
    assert_eq!(a.home_recent()[0].opened_ms, Some(opened));

    assert!(a.save_as(&copy));
    assert_eq!(a.recent_change_count(), changes_before + 2);
    let rows = a.home_recent();
    assert_eq!(rows[0].path, copy);
    assert!(rows[0].opened_ms.expect("copy opened") > opened);
    assert_eq!(rows[1].opened_ms, Some(opened));
}

// parity: SessionTabsTests::mediaOpenedWithoutADocumentGetsOne
#[test]
fn media_opened_without_a_document_gets_one() {
    let home1 = TempDir::new("media-doc-1");
    let files = TempDir::new("media-doc-files");
    let cfr = write_dummy_media(&files.file("cfr.mkv"));
    let cfr_str = cfr.to_string_lossy().into_owned();

    let mut a = SessionTabsController::with_profile_folder(home1.path());
    assert!(a.tabs().is_empty());
    assert!(a.open_video(&cfr_str));
    assert_eq!(a.tabs().len(), 1);
    assert!(a.target_untitled());
    assert!(a.video().has_video());
    assert!(a.open_video(&cfr_str));
    assert_eq!(a.tabs().len(), 1);

    let home2 = TempDir::new("media-doc-2");
    let mut b = SessionTabsController::with_profile_folder(home2.path());
    assert!(b.tabs().is_empty());
    assert!(b.open_dummy_audio());
    assert_eq!(b.tabs().len(), 1);
    assert!(b.target_untitled());

    let home3 = TempDir::new("media-doc-3");
    let mut c = SessionTabsController::with_profile_folder(home3.path());
    assert!(c.home());
    assert!(c.open_reference(&write_subtitles(&files.file("media-reference.ass"), "r", 3)));
    assert!(c.tabs().is_empty());
    assert!(!c.home());
    assert!(!c.open_video(&cfr_str));
    assert!(c.tabs().is_empty());
    assert!(c.workspace().editing_target().is_none());
}

#[cfg(unix)]
#[test]
fn symlink_session_targets_are_refused() {
    use std::os::unix::fs::symlink;

    let home = TempDir::new("symlink-session-home");
    let files = TempDir::new("symlink-session-files");
    let real = files.file("real.hksession");
    fs::write(&real, r#"{"version": 1, "tabs": []}"#).expect("write real");
    let link = home.file("link.hksession");
    symlink(&real, &link).expect("create symlink");

    let mut app = SessionTabsController::with_profile_folder(home.path());
    assert!(!app.review_session(Some(&link), &[]).ok);
    assert_eq!(
        app.save_session_to(&link, true),
        Err(SaveSessionError::ReadOnly)
    );
}
