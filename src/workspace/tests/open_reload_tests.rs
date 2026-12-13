use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use hikari_ass::lyrics_import::LyricsProblemKind;
use hikari_document::Command;
use hikari_subtitle::LineVisibility;
use hikari_workspace::{
    CloseChoice, CloseThen, DropKind, DroppedInput, ExternalChange, OpenProblem,
    OpenReloadController, grid_filter_by,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-open-reload-{tag}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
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

fn lyrics_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/lyrics")
        .join(name)
}

fn write_ass_bytes(dir: &TempDir, name: &str, text: &[u8]) -> PathBuf {
    let path = dir.file(name);
    let mut bytes = Vec::from(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,"
            .as_slice(),
    );
    bytes.extend_from_slice(text);
    bytes.push(b'\n');
    fs::write(&path, bytes).expect("write ass fixture");
    path
}

fn write_ass(dir: &TempDir, name: &str, text: &str) -> PathBuf {
    write_ass_bytes(dir, name, text.as_bytes())
}

fn target_text(app: &OpenReloadController) -> String {
    let session = app.target_session().expect("target session");
    let first = session.document().lines().next().expect("first line");
    String::from_utf8_lossy(&first.text).into_owned()
}

fn edit_first_line(app: &mut OpenReloadController, text: &str) {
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

// parity: OpenReloadTests::aFailedOpenChangesNothing
#[test]
fn a_failed_open_changes_nothing() {
    let dir = TempDir::new("failed-open");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "kept.ass", "kept")).is_ok());
    edit_first_line(&mut app, "unsaved");

    let result = app.review_open(&dir.file("missing.ass"));
    assert!(!result.ok);
    assert!(matches!(
        result.problem,
        Some(OpenProblem::CouldNotOpen { ref file_name, .. }) if file_name == "missing.ass"
    ));
    assert_eq!(app.target_title(), Some("kept.ass"));
    assert_eq!(target_text(&app), "unsaved");
    assert!(app.target_session().expect("target").is_dirty());
}

// parity: OpenReloadTests::lyricsOpenAsAnUntitledAssDocument
#[test]
fn lyrics_open_as_an_untitled_ass_document() {
    let dir = TempDir::new("lyrics-untitled");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "kept.ass", "kept")).is_ok());

    let lrc = dir.file("enhanced.lrc");
    fs::copy(lyrics_fixture("enhanced.lrc"), &lrc).expect("copy enhanced.lrc");

    let result = app.review_open(&lrc);
    assert!(result.ok);
    assert!(result.rows.is_empty());
    let outcome = app.finish_close();
    assert!(outcome.finished);

    assert_eq!(app.target_title(), Some("enhanced.ass"));
    assert_eq!(
        target_text(&app),
        "{\\k20}{\\k70}Twinkle, {\\k70}twinkle, {\\k50}little {\\k90}star"
    );
    assert_eq!(
        app.target_session()
            .expect("target")
            .document()
            .lines()
            .count(),
        6
    );
    assert!(app.target_session().expect("target").is_dirty());
    assert!(app.target_untitled());

    let values = app.save_dialog_values().expect("save dialog values");
    assert_eq!(values.file, Some(dir.file("enhanced")));
    assert_eq!(values.extension, "ass");
}

// parity: OpenReloadTests::importedFormatsOpenAsSubtitlesFromTheCommandLineADropAndRecentlyOpened
#[test]
fn imported_formats_open_as_subtitles_from_cli_drop_and_recent() {
    let dir = TempDir::new("imported-formats");
    let mut files = Vec::new();
    for name in ["decoded.krc", "decoded.qrc"] {
        let dest = dir.file(&format!("cli-{name}"));
        fs::copy(lyrics_fixture(name), &dest).expect("copy lyrics fixture");
        files.push(dest);
    }
    for name in ["cli-clip.ytt", "cli-clip.srv3"] {
        let dest = dir.file(name);
        fs::write(
            &dest,
            r#"<timedtext format="3"><body><p t="1000" d="2000">Hello</p></body></timedtext>"#,
        )
        .expect("write ytt fixture");
        files.push(dest);
    }

    for path in files {
        let stem = path.file_stem().expect("stem").to_string_lossy();
        let expected_title = format!("{stem}.ass");

        let mut app = OpenReloadController::new();
        assert!(!app.open_start_file(&path));
        assert_eq!(app.target_title(), Some(expected_title.as_str()));
        assert!(app.target_untitled());

        let dropped = app.open_dropped(&[DroppedInput::LocalFile(path.clone())]);
        assert_eq!(dropped.kind, DropKind::Subtitles);

        let recent = app.recent_subtitles();
        assert!(!recent.is_empty());
        assert_eq!(recent[0].path.file_name(), path.file_name());

        let tabs_before = app.tab_titles().len();
        let forwarded = app.open_forwarded(&[recent[0].path.clone()]);
        assert_eq!(forwarded.kind, DropKind::None);
        assert_eq!(app.tab_titles().len(), tabs_before + 1);
        assert_eq!(app.target_title(), Some(expected_title.as_str()));
    }
}

// parity: OpenReloadTests::youTubeTimedTextOpensAsAnUntitledAssDocument
#[test]
fn youtube_timed_text_opens_as_an_untitled_ass_document() {
    let dir = TempDir::new("ytt-untitled");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "kept.ass", "kept")).is_ok());

    let ytt = dir.file("clip.ytt");
    fs::write(
        &ytt,
        r#"<timedtext format="3"><body><p t="1000" d="2000">Hello</p></body></timedtext>"#,
    )
    .expect("write clip.ytt");

    let result = app.review_open(&ytt);
    assert!(result.ok);
    app.finish_close();

    assert_eq!(app.target_title(), Some("clip.ass"));
    assert_eq!(
        target_text(&app),
        "{\\c&HFFFFFF&\\1a&H0&\\3c&H080808&\\3a&H3F&}Hello"
    );
    assert!(app.target_session().expect("target").is_dirty());
    assert!(app.target_untitled());

    let values = app.save_dialog_values().expect("save dialog values");
    assert_eq!(values.file, Some(dir.file("clip")));
    assert_eq!(values.extension, "ass");
}

// parity: OpenReloadTests::refusedYouTubeTimedTextNamesTheReasonAndChangesNothing
#[test]
fn refused_youtube_timed_text_names_the_reason_and_changes_nothing() {
    let dir = TempDir::new("ytt-refused");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "kept.ass", "kept")).is_ok());
    edit_first_line(&mut app, "unsaved");

    let ytt = dir.file("edge.ytt");
    fs::write(
        &ytt,
        r#"<timedtext><head><pen id="1" et="9"/></head></timedtext>"#,
    )
    .expect("write edge.ytt");

    let result = app.review_open(&ytt);
    assert!(!result.ok);
    assert_eq!(
        result.problem,
        Some(OpenProblem::Srv3Import {
            file_name: String::from("edge.ytt"),
            reason: String::from("Specified argument was out of the range of valid values."),
        })
    );
    assert_eq!(app.target_title(), Some("kept.ass"));
    assert_eq!(target_text(&app), "unsaved");
    assert_eq!(app.workspace().documents().len(), 1);
}

// parity: OpenReloadTests::malformedLyricsNameTheLineAndChangeNothing
#[test]
fn malformed_lyrics_name_the_line_and_change_nothing() {
    let dir = TempDir::new("malformed-lyrics");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "kept.ass", "kept")).is_ok());
    edit_first_line(&mut app, "unsaved");

    let malformed = app.review_open(&lyrics_fixture("malformed.lrc"));
    assert!(!malformed.ok);
    assert_eq!(
        malformed.problem,
        Some(OpenProblem::LyricsImport {
            file_name: String::from("malformed.lrc"),
            line: 3,
            kind: LyricsProblemKind::TimeGoesBack,
            excerpt: String::from("<00:04.20>"),
        })
    );

    let outside_path = dir.file("outside.ttml");
    fs::write(
        &outside_path,
        r#"<tt><body><div begin="0" end="2"><p begin="3">x</p></div></body></tt>"#,
    )
    .expect("write outside.ttml");
    let outside = app.review_open(&outside_path);
    assert!(!outside.ok);
    assert_eq!(
        outside.problem,
        Some(OpenProblem::LyricsImport {
            file_name: String::from("outside.ttml"),
            line: 1,
            kind: LyricsProblemKind::OutsideParent,
            excerpt: String::from("3"),
        })
    );

    let long_path = dir.file("long.ttml");
    let mut long_bytes = Vec::from(b"<tt><body><p>".as_slice());
    long_bytes.extend(std::iter::repeat_n(b'a', 58));
    long_bytes.extend_from_slice(b"\xF0\x9F\x8E\xA4 b c d</p></body></tt>");
    fs::write(&long_path, long_bytes).expect("write long.ttml");
    let cut = app.review_open(&long_path);
    assert!(!cut.ok);
    let expected_excerpt = format!("{}\u{2026}", "a".repeat(58));
    assert_eq!(
        cut.problem,
        Some(OpenProblem::LyricsImport {
            file_name: String::from("long.ttml"),
            line: 1,
            kind: LyricsProblemKind::MissingTime,
            excerpt: expected_excerpt,
        })
    );

    assert_eq!(app.target_title(), Some("kept.ass"));
    assert_eq!(target_text(&app), "unsaved");
    assert_eq!(app.workspace().documents().len(), 1);
}

// parity: OpenReloadTests::aCleanTargetIsReplacedAtOnce
#[test]
fn a_clean_target_is_replaced_at_once() {
    let dir = TempDir::new("clean-replace");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "first.ass", "one")).is_ok());

    let result = app.review_open(&write_ass(&dir, "second.ass", "two"));
    assert!(result.ok);
    assert!(result.rows.is_empty());
    app.finish_close();

    assert_eq!(app.target_title(), Some("second.ass"));
    assert_eq!(target_text(&app), "two");
    assert_eq!(app.workspace().documents().len(), 1);
}

// parity: OpenReloadTests::unsavedWorkIsReviewedBeforeTheReplacement
#[test]
fn unsaved_work_is_reviewed_before_the_replacement() {
    let dir = TempDir::new("unsaved-review");
    let mut app = OpenReloadController::new();
    assert!(app.open_file(&write_ass(&dir, "work.ass", "one")).is_ok());
    edit_first_line(&mut app, "unsaved");

    let other = write_ass(&dir, "other.ass", "two");
    let result = app.review_open(&other);
    assert!(result.ok);
    assert_eq!(result.rows.len(), 1);
    app.cancel_close();
    assert_eq!(target_text(&app), "unsaved");

    let close_rows = app.review_close(CloseThen::Close);
    assert_eq!(close_rows.len(), 1);
    app.cancel_close();
    assert_eq!(app.target_title(), Some("work.ass"));

    let result = app.review_open(&other);
    assert_eq!(result.rows.len(), 1);
    let choices: Vec<CloseChoice> = result
        .rows
        .iter()
        .map(|row| CloseChoice::discard(row.id))
        .collect();
    let outcome = app.resolve_close(&choices);
    assert!(outcome.finished);
    assert_eq!(app.target_title(), Some("other.ass"));
    assert_eq!(target_text(&app), "two");
}

// parity: OpenReloadTests::theRecentListFollowsOpensAndSavesAndPersists
#[test]
fn the_recent_list_follows_opens_and_saves_and_persists() {
    let dir = TempDir::new("recent-persist");
    let settings_dir = dir.file("profile");
    fs::create_dir_all(&settings_dir).expect("create profile dir");
    let a1 = write_ass(&dir, "a.ass", "a");
    let b1 = write_ass(&dir, "b.ass", "b");
    let saved = dir.file("c.ass");

    {
        let mut app = OpenReloadController::with_settings_folder(&settings_dir);
        assert!(app.open_file(&a1).is_ok());
        assert!(app.review_open(&b1).ok);
        app.finish_close();
        assert!(app.save_as(&saved));
        assert_eq!(app.recent_entries().len(), 3);
        assert!(app.recent_change_count() >= 3);
        assert_eq!(PathBuf::from(&app.recent_entries()[0]), saved);
        assert_eq!(PathBuf::from(&app.recent_entries()[1]), b1);
        assert_eq!(PathBuf::from(&app.recent_entries()[2]), a1);
    }

    let again = OpenReloadController::with_settings_folder(&settings_dir);
    assert_eq!(again.recent_entries().len(), 3);
    fs::remove_file(&b1).expect("remove b.ass");
    let rows = again.recent_subtitles();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].label, "1 c.ass");
    assert_eq!(rows[1].label, "2 a.ass");

    {
        let mut kept = OpenReloadController::with_settings_folder(&settings_dir);
        assert_eq!(kept.recent_entries().len(), 3);
        assert!(kept.remove_missing_recent());
    }

    let final_app = OpenReloadController::with_settings_folder(&settings_dir);
    assert_eq!(final_app.recent_entries().len(), 2);
}

// parity: OpenReloadTests::hiddenGridColumnsPersist
#[test]
fn hidden_grid_columns_persist() {
    let dir = TempDir::new("hidden-columns");
    let settings_dir = dir.file("profile");
    fs::create_dir_all(&settings_dir).expect("create profile dir");

    {
        let mut app = OpenReloadController::with_settings_folder(&settings_dir);
        assert_eq!(app.hidden_columns(), 0);
        app.toggle_column(8192);
        app.toggle_column(1);
    }

    let again = OpenReloadController::with_settings_folder(&settings_dir);
    assert_eq!(again.hidden_columns(), 8193);
}

// parity: OpenReloadTests::filteringPreferencesPersistAndFilterAfterLoading
#[test]
fn filtering_preferences_persist_and_filter_after_loading() {
    let dir = TempDir::new("filter-after-load");
    let settings_dir = dir.file("profile");
    fs::create_dir_all(&settings_dir).expect("create profile dir");
    let path = dir.file("comments.ass");
    fs::write(
        &path,
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,shown\nComment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,note\n",
    )
    .expect("write comments.ass");

    {
        let mut app = OpenReloadController::with_settings_folder(&settings_dir);
        app.set_filter_by(grid_filter_by::COMMENTS, true);
        app.set_filter_after_load(true);
        app.set_filter_inverted(false);
    }

    let mut again = OpenReloadController::with_settings_folder(&settings_dir);
    assert_eq!(again.grid_filter().filter_by, grid_filter_by::COMMENTS);
    assert!(again.grid_filter().after_load);
    assert!(again.open_file(&path).is_ok());

    let session = again.target_session().expect("target");
    let lines: Vec<_> = session.document().lines().collect();
    assert_eq!(lines[0].visibility, LineVisibility::Visible);
    assert_eq!(lines[1].visibility, LineVisibility::Hidden);
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(b"Filtering".as_slice())
    );
    assert!(again.target_is_filtered());
}

// parity: OpenReloadTests::aChangedFileIsOfferedOnceAndReloads
#[test]
fn a_changed_file_is_offered_once_and_reloads() {
    let dir = TempDir::new("changed-reload");
    let mut app = OpenReloadController::new();
    let path = write_ass(&dir, "changed.ass", "old");
    assert!(app.open_file(&path).is_ok());
    assert_eq!(app.external_change(), None);

    edit_first_line(&mut app, "mine");
    write_ass(&dir, "changed.ass", "theirs");
    let later = SystemTime::now() + Duration::from_secs(10);
    File::options()
        .write(true)
        .open(&path)
        .expect("open changed.ass")
        .set_modified(later)
        .expect("set mtime");

    assert_eq!(app.external_change(), Some(ExternalChange::Modified));
    assert_eq!(app.external_change(), None);
    assert!(app.reload_target());
    assert_eq!(target_text(&app), "theirs");
    let session = app.target_session().expect("target");
    assert!(!session.is_dirty());
    assert_eq!(session.history_size(), 1);
    assert!(session.selection().active.is_some());
}

// parity: OpenReloadTests::aFailedReloadKeepsTheDocument
#[test]
fn a_failed_reload_keeps_the_document() {
    let dir = TempDir::new("failed-reload");
    let mut app = OpenReloadController::new();
    let path = write_ass(&dir, "vanish.ass", "old");
    assert!(app.open_file(&path).is_ok());
    edit_first_line(&mut app, "mine");
    fs::remove_file(&path).expect("remove vanish.ass");

    assert!(!app.reload_target());
    assert_eq!(target_text(&app), "mine");
    assert!(app.target_session().expect("target").is_dirty());
}

// parity: OpenReloadTests::aLegacyEncodingIsSuggestedAndReopensAsUtf8
#[test]
fn a_legacy_encoding_is_suggested_and_reopens_as_utf8() {
    let dir = TempDir::new("legacy-encoding");
    let sjis_unit: &[u8] = b"\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x81\x41\x90\xa2\x8a\x45\x81\x42\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x8e\x9a\x96\x8b\x82\xc5\x82\xb7\x81\x42";
    let mut japanese = Vec::with_capacity(sjis_unit.len() * 3);
    for _ in 0..3 {
        japanese.extend_from_slice(sjis_unit);
    }

    {
        let mut app = OpenReloadController::new();
        assert!(
            app.open_file(&write_ass(&dir, "plain.ass", "日本語"))
                .is_ok()
        );
        assert_eq!(app.encoding_suggestion(), None);
        assert!(app.can_reopen_with_encoding());
    }

    {
        let mut app = OpenReloadController::new();
        let path = write_ass_bytes(&dir, "legacy.ass", &japanese);
        assert!(app.open_file(&path).is_ok());
        assert_eq!(app.encoding_suggestion().as_deref(), Some("Shift-JIS"));

        let rows = app.reopen_encodings();
        assert_eq!(rows.len(), 17);
        assert_eq!(rows[0].label, "Shift-JIS");
        assert_eq!(rows[1].name, "UTF-8");
        let as_read = target_text(&app);

        assert!(!app.reopen_with_encoding("UTF-8"));
        assert_eq!(target_text(&app), as_read);
        assert!(!app.target_session().expect("target").is_dirty());

        assert!(app.reopen_with_encoding(&rows[0].name));
        let expected = "こんにちは、世界。日本語の字幕です。".repeat(3);
        assert_eq!(target_text(&app), expected);
        assert!(app.target_session().expect("target").is_dirty());
        assert_eq!(app.encoding_suggestion(), None);

        assert!(app.save_as(&path));
        let saved = fs::read(&path).expect("read saved legacy.ass");
        assert!(
            saved
                .windows(expected.len())
                .any(|w| w == expected.as_bytes())
        );
        assert!(!app.target_session().expect("target").is_dirty());
    }

    {
        let mut app = OpenReloadController::new();
        assert!(
            app.open_file(&write_ass_bytes(&dir, "dismissed.ass", &japanese))
                .is_ok()
        );
        assert_eq!(app.encoding_suggestion().as_deref(), Some("Shift-JIS"));
        let before = app.encoding_suggestion_change_count();
        app.dismiss_encoding_suggestion();
        assert_eq!(app.encoding_suggestion_change_count(), before + 1);
        assert_eq!(app.encoding_suggestion(), None);
    }
}

// parity: OpenReloadTests::aRemovedFileMakesTheDocumentUnsavedOnce
#[test]
fn a_removed_file_makes_the_document_unsaved_once() {
    let dir = TempDir::new("removed-once");
    let mut app = OpenReloadController::new();
    let path = write_ass(&dir, "removed.ass", "x");
    assert!(app.open_file(&path).is_ok());
    assert!(!app.target_session().expect("target").is_dirty());

    fs::remove_file(&path).expect("remove file");
    assert_eq!(app.external_change(), Some(ExternalChange::Removed));
    assert!(app.target_session().expect("target").is_dirty());
    assert_eq!(app.external_change(), None);
}

// parity: OpenReloadTests::droppedFilesFollowTheLegacyRules
#[test]
fn dropped_files_follow_the_legacy_rules() {
    let dir = TempDir::new("dropped-rules");
    let mut app = OpenReloadController::new();
    let b = write_ass(&dir, "drop-b.srt", "b");
    let c = write_ass(&dir, "drop-a.ass", "a");

    let one = app.open_dropped(&[DroppedInput::LocalFile(c.clone())]);
    assert_eq!(one.kind, DropKind::Subtitles);
    assert_eq!(one.path, Some(c.clone()));
    assert_eq!(
        app.open_dropped(&[DroppedInput::LocalFile(dir.file("x.mkv"))])
            .kind,
        DropKind::Video
    );
    assert_eq!(
        app.open_dropped(&[DroppedInput::LocalFile(dir.file("x.7z"))])
            .kind,
        DropKind::None
    );
    assert_eq!(
        app.open_dropped(&[DroppedInput::LocalFile(dir.file("k_keyframes.txt"))])
            .kind,
        DropKind::None
    );
    assert_eq!(
        app.open_dropped(&[DroppedInput::RemoteUrl(String::from(
            "https://example.com/a.ass"
        ))])
        .kind,
        DropKind::None
    );

    let several = app.open_dropped(&[
        DroppedInput::LocalFile(b),
        DroppedInput::LocalFile(c),
        DroppedInput::LocalFile(dir.file("x.zip")),
    ]);
    assert_eq!(several.kind, DropKind::Files);
    assert!(several.rows.is_empty());
    assert_eq!(app.tab_titles(), vec!["drop-a.ass", "drop-b.srt"]);
    assert_eq!(app.current_tab_index(), Some(1));
}

#[cfg(unix)]
#[test]
fn symlink_reads_and_writes_are_refused() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new("symlink-guard");
    let real = write_ass(&dir, "real.ass", "hello");
    let link = dir.file("link.ass");
    symlink(&real, &link).expect("create symlink");

    let mut app = OpenReloadController::new();
    let review = app.review_open(&link);
    assert!(!review.ok);
    assert!(matches!(
        review.problem,
        Some(OpenProblem::CouldNotOpen { .. })
    ));

    assert!(app.open_file(&real).is_ok());
    edit_first_line(&mut app, "changed");
    assert!(!app.save_as(&link));
}
