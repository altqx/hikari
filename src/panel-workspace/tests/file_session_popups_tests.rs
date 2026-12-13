use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_workspace::{
    CloseQuestionAnswer, ContinueCardMode, DiskSaveAnswer, FileSessionPopupsController,
    InlineBannerBarView, InlineBarSeverity, MkvLoadState, ReadOnlyAnswer, RestoreFileKind,
    SaveRoute, StartupOfferKind, UnresolvedRestoreEntry,
};
use hikari_settings::{Defaults, FileStore, WindowId, ids};
use hikari_shell::{
    FileDialogRole, LastDirMemory, VIDEO_EXTENSIONS, audio_filters, install_shell_globals,
    path_to_file_url, video_filters,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-popups-{prefix}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_ass_bytes(path: &Path, text: &[u8]) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    let mut f = File::create(path).expect("create ass file");
    f.write_all(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,",
    )
    .expect("write ass header");
    f.write_all(text).expect("write ass text");
    f.write_all(b"\n").expect("write ass newline");
    path.to_path_buf()
}

fn write_ass(path: &Path, text: &str) -> PathBuf {
    write_ass_bytes(path, text.as_bytes())
}

fn read_all_string(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn change_on_disk(path: &Path, text: &str) {
    let prev_mtime = fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .unwrap_or_else(SystemTime::now);
    write_ass(path, text);
    let later = prev_mtime + Duration::from_secs(2);
    if let Ok(file) = OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(later);
    }
}

fn set_file_writable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
    #[cfg(windows)]
    {
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn open_settings(dir: &TempDirGuard) -> FileStore {
    let settings_dir = dir.file("settings");
    fs::create_dir_all(&settings_dir).expect("create settings dir");
    FileStore::open(settings_dir, Defaults::default())
}

// parity: FileSessionPopupsTests::aFileChangedOnDiskIsABarOnItsDocument
#[test]
fn a_file_changed_on_disk_is_a_bar_on_its_document() {
    let dir = TempDirGuard::new("disk-bar");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/changed.ass"), "mine");
    ctrl.open_file(&path).expect("open file");

    ctrl.check_external_change();
    assert!(!ctrl.disk_change_bar(&i18n).visible);

    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    let bar = ctrl.disk_change_bar(&i18n);
    assert!(bar.visible);
    assert_eq!(bar.severity, InlineBarSeverity::Info);
    assert_eq!(bar.text, "changed.ass was changed by another program.");
    assert!(!bar.closable);

    assert!(ctrl.duplicate_lines());
    let bar = ctrl.disk_change_bar(&i18n);
    assert_eq!(bar.severity, InlineBarSeverity::Warning);
    assert_eq!(
        bar.text,
        "changed.ass was changed by another program. Reloading drops the changes you made here."
    );

    ctrl.add_page();
    assert!(!ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.select_tab(0));
    assert!(ctrl.disk_change_bar(&i18n).visible);

    let documents_before = ctrl.document_count();
    assert!(ctrl.compare_with_file_on_disk());
    assert!(ctrl.comparison().reference().is_some());
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert_eq!(ctrl.document_count(), documents_before + 1);

    let tabs_before = ctrl.tabs().len();
    assert!(ctrl.compare_with_file_on_disk());
    assert!(ctrl.comparison().reference().is_some());
    assert_eq!(ctrl.tabs().len(), tabs_before);
    assert_eq!(ctrl.document_count(), documents_before + 1);

    change_on_disk(&path, "theirs twice");
    assert!(ctrl.keep_mine(&i18n));
    assert!(!ctrl.disk_change_bar(&i18n).visible);
    let target = ctrl.editing_target().unwrap();
    assert_eq!(
        ctrl.store()
            .session(target)
            .unwrap()
            .document()
            .lines()
            .count(),
        2
    );
    ctrl.check_external_change();
    assert!(!ctrl.disk_change_bar(&i18n).visible);

    assert!(ctrl.save_subtitles(None, false, &i18n));
    ctrl.wait_for_writes();
    assert_eq!(read_all_string(&path).matches("mine").count(), 2);

    change_on_disk(&path, "theirs again");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.reload_target(&i18n));
    assert!(!ctrl.disk_change_bar(&i18n).visible);
    assert_eq!(ctrl.first_line_text().as_deref(), Some("theirs again"));

    change_on_disk(&path, "theirs third");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.duplicate_lines());

    assert!(ctrl.save_subtitles(None, false, &i18n));
    let q = ctrl.disk_save_question().expect("disk save question shown");
    assert!(q.visible);
    assert_eq!(q.text, "“changed.ass” was changed by another program.");
    assert!(ctrl.answer_disk_save_question(DiskSaveAnswer::Cancel, &i18n));
    assert!(ctrl.disk_save_question().is_none());
    ctrl.wait_for_writes();
    assert!(read_all_string(&path).contains("theirs third"));
    assert!(ctrl.disk_change_bar(&i18n).visible);

    assert!(ctrl.save_subtitles(None, false, &i18n));
    assert!(ctrl.disk_save_question().is_some());
    assert!(ctrl.answer_disk_save_question(DiskSaveAnswer::SaveOver, &i18n));
    assert!(!ctrl.disk_change_bar(&i18n).visible);
    ctrl.wait_for_writes();
    let saved = read_all_string(&path);
    assert_eq!(saved.matches("theirs again").count(), 2);
    assert!(!saved.contains("theirs third"));
}

// parity: FileSessionPopupsTests::aReloadComparesAgain
#[test]
fn a_reload_compares_again() {
    let dir = TempDirGuard::new("reload-compare");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/compared.ass"), "mine");
    let document = ctrl.open_file(&path).expect("open file");

    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.compare_with_file_on_disk());
    assert!(ctrl.comparison().active());
    assert!(ctrl.comparison().has_differences(document));

    assert!(ctrl.reload_target(&i18n));
    assert!(!ctrl.disk_change_bar(&i18n).visible);
    assert_eq!(ctrl.first_line_text().as_deref(), Some("theirs"));
    assert!(ctrl.comparison().table(document).is_some());
    assert!(!ctrl.comparison().has_differences(document));
}

// parity: FileSessionPopupsTests::aLegacyEncodingBarReopensAndTheMenuOffersEveryEncoding
#[test]
fn a_legacy_encoding_bar_reopens_and_the_menu_offers_every_encoding() {
    let dir = TempDirGuard::new("legacy-enc");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let sjis_bytes = b"\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x81\x41\x90\xa2\x8a\x45\x81\x42\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x8e\x9a\x96\x8b\x82\xc5\x82\xb7\x81\x42\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x81\x41\x90\xa2\x8a\x45\x81\x42\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x8e\x9a\x96\x8b\x82\xc5\x82\xb7\x81\x42\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x81\x41\x90\xa2\x8a\x45\x81\x42\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x8e\x9a\x96\x8b\x82\xc5\x82\xb7\x81\x42";
    let path = write_ass_bytes(&dir.file("encoding/legacy.ass"), sjis_bytes);
    let doc = ctrl.open_file(&path).expect("open legacy file");

    let bar = ctrl.encoding_bar(&i18n);
    assert!(bar.visible);
    assert!(
        bar.text.contains("Shift-JIS"),
        "unexpected bar text: {}",
        bar.text
    );
    assert_eq!(bar.reopen_label, "Reopen as Shift-JIS");

    assert!(ctrl.reopen_with_encoding_enabled());
    ctrl.open_encoding_chooser(&i18n);
    let chooser = ctrl.encoding_chooser();
    assert!(chooser.opened);
    assert_eq!(chooser.rows.len(), 17);
    assert_eq!(chooser.rows[0].text, "Shift-JIS");
    assert_eq!(chooser.rows[0].detail, "Detected");

    ctrl.dismiss_encoding_chooser();
    assert!(!ctrl.encoding_chooser().opened);
    assert!(ctrl.encoding_bar(&i18n).visible);

    assert!(ctrl.reopen_with_suggested_encoding(&i18n));
    assert!(!ctrl.encoding_bar(&i18n).visible);
    let line = ctrl.first_line_text().expect("first line");
    assert!(
        line.starts_with("こんにちは、世界。"),
        "unexpected line: {line}"
    );
    assert!(ctrl.store().session(doc).unwrap().is_dirty());
}

// parity: FileSessionPopupsTests::theAudioPickerListsWebmMatroskaAudioAndOpus
#[test]
fn the_audio_picker_lists_webm_matroska_audio_and_opus() {
    let i18n = I18n::bundled();
    let filters = audio_filters();
    assert!(!filters.is_empty());
    let audio = filters[0].formatted_name_filter(&i18n);
    for pattern in ["*.webm", "*.mka", "*.opus"] {
        assert!(
            audio.contains(pattern),
            "audio filter missing {pattern}: {audio}"
        );
    }
}

// parity: FileSessionPopupsTests::theVideoPickersListEveryVideoExtension
#[test]
fn the_video_pickers_list_every_video_extension() {
    let dir = TempDirGuard::new("video-ext");
    let i18n = I18n::bundled();
    let patterns = VIDEO_EXTENSIONS
        .iter()
        .map(|ext| format!("*.{ext}"))
        .collect::<Vec<_>>()
        .join(" ");
    let expected = format!("Video ({patterns})");

    let open_video = video_filters();
    assert_eq!(open_video[0].formatted_name_filter(&i18n), expected);

    let ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let entry = UnresolvedRestoreEntry {
        row: 0,
        tab_index: 0,
        document: hikari_document::DocumentId(1),
        kind: RestoreFileKind::Video,
        path: dir.file("gone/ep01.mkv"),
    };
    let relink = ctrl.relink_dialog_request(&entry, None, WindowId(0));
    assert_eq!(relink.filters[0].formatted_name_filter(&i18n), expected);
}

// parity: FileSessionPopupsTests::pickersStartWhereTheirKindWasLeft
#[test]
fn pickers_start_where_their_kind_was_left() {
    let dir = TempDirGuard::new("picker-folders");
    let mut settings = open_settings(&dir);
    let window = WindowId(0);
    let keyframes = write_ass(&dir.file("frames/keys.txt"), "x");

    let mut mem = LastDirMemory::new();
    mem.remember_chosen_in_settings(
        FileDialogRole::Keyframes,
        &keyframes,
        false,
        &mut settings,
        window,
    );
    let rows = settings.list(ids::WORKSPACE_PICKER_FOLDERS, window);
    let expected_row = format!("keyframes\t{}", path_to_file_url(&dir.file("frames")));
    assert!(
        rows.contains(&expected_row),
        "expected {expected_row} in {rows:?}"
    );

    settings
        .set(
            ids::WORKSPACE_PICKER_FOLDERS,
            vec![format!("video\t{}", path_to_file_url(dir.path()))],
        )
        .expect("set pickerFolders");
    let resolved = mem.resolve(FileDialogRole::Video, None, None, Some(&settings), window);
    assert_eq!(resolved, dir.path());
}

// parity: FileSessionPopupsTests::missingSessionFilesAreBarsOnTheirTab
#[test]
fn missing_session_files_are_bars_on_their_tab() {
    let dir = TempDirGuard::new("missing-session");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);

    let restore_dir = dir.file("restore");
    fs::create_dir_all(&restore_dir).expect("create restore dir");
    write_ass(&restore_dir.join("here.ass"), "here");
    let d_str = restore_dir.to_string_lossy().replace('\\', "/");
    let kls_path = restore_dir.join("partial.kls");
    let kls_content = format!(
        "\u{FEFF}[HikariSub v0.0.1]\r\nTab: 0\r\nVideo: \r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d_str}/here.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\nTab: 1\r\nVideo: {d_str}/missing.mkv\r\nPosition: 0\r\nFFMS2: 1\r\nSubtitles: {d_str}/gone.ass\r\nActive: 0\r\nScroll: 0\r\nEditor: 1\r\n"
    );
    fs::write(&kls_path, kls_content.as_bytes()).expect("write kls");

    ctrl.load_legacy_session(&kls_path).expect("load kls");
    assert_eq!(ctrl.tab_titles(&i18n), vec!["here.ass", "Untitled"]);
    assert_eq!(ctrl.unresolved_restores().len(), 2);
    assert_eq!(ctrl.current_tab_index(), Some(1));

    let bars = ctrl.unresolved_bars_for_current_tab(&i18n);
    assert_eq!(bars.len(), 2);
    assert_eq!(
        bars[0].text,
        "gone.ass, this tab’s subtitles, was not found."
    );
    assert_eq!(
        bars[1].text,
        "missing.mkv, this tab’s video, was not found."
    );
    assert!(!bars[0].closable);
    assert_eq!(bars[0].retry_label, "Retry");
    assert_eq!(bars[0].relink_label, "Relink…");
    assert_eq!(bars[0].remove_label, "Remove");

    assert!(ctrl.select_tab(0));
    assert!(ctrl.unresolved_bars_for_current_tab(&i18n).is_empty());

    assert!(ctrl.select_tab(1));
    let bars = ctrl.unresolved_bars_for_current_tab(&i18n);
    assert_eq!(bars.len(), 2);

    let remove_row = bars[1].row;
    let retry_row = bars[0].row;
    assert!(ctrl.remove_restore(remove_row));
    assert_eq!(ctrl.unresolved_bars_for_current_tab(&i18n).len(), 1);
    assert_eq!(ctrl.unresolved_restores().len(), 1);

    write_ass(&restore_dir.join("gone.ass"), "found");
    assert!(ctrl.retry_restore(retry_row));
    assert!(ctrl.unresolved_bars_for_current_tab(&i18n).is_empty());
    assert!(ctrl.unresolved_restores().is_empty());
    assert_eq!(ctrl.tab_titles(&i18n), vec!["here.ass", "gone.ass"]);
}

// parity: FileSessionPopupsTests::askingToRestoreIsACardOnHome
#[test]
fn asking_to_restore_is_a_card_on_home() {
    let dir = TempDirGuard::new("ask-home");
    let i18n = I18n::bundled();
    let recovery_dir = dir.file("Recovery");
    let mut settings = open_settings(&dir);
    let window = WindowId(0);

    {
        let mut before = FileSessionPopupsController::new(&recovery_dir, 0);
        before
            .open_file(write_ass(&dir.file("ask/last.ass"), "l"))
            .expect("open last.ass");
        before.save_last_session(true);
    }

    settings
        .set(ids::SESSION_RESTORE, 1_i64)
        .expect("set ask mode");
    let mut ctrl = FileSessionPopupsController::new(&recovery_dir, 1);
    ctrl.start_session(Some(&settings), window);

    let card = ctrl.home_continue_card(&i18n);
    assert!(card.visible);
    assert_eq!(card.shows, ContinueCardMode::Ask);
    assert!(!ctrl.startup_bar(&i18n).visible);
    assert!(ctrl.tab_titles(&i18n).is_empty());
    assert_eq!(card.title, "Restore the last session?");
    assert_eq!(card.line, "1 document · last.ass");
    assert!(card.show_restore);
    assert!(!card.show_autosaves);
    assert!(!card.show_dismiss);
    assert!(card.show_always_checkbox);

    ctrl.startup_offer().set_restore_always(true, &mut settings);
    assert_eq!(settings.integer(ids::SESSION_RESTORE, window), 2);

    assert!(ctrl.restore_startup_offer());
    assert_eq!(ctrl.tab_titles(&i18n), vec!["last.ass"]);
    assert_ne!(ctrl.home_continue_card(&i18n).shows, ContinueCardMode::Ask);
    assert!(!ctrl.startup_bar(&i18n).visible);
}

// parity: FileSessionPopupsTests::closingAFileChangedOnDiskAsksToSaveOverIt
#[test]
fn closing_a_file_changed_on_disk_asks_to_save_over_it() {
    let dir = TempDirGuard::new("close-save-over");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/closing.ass"), "mine");
    ctrl.open_file(&path).expect("open file");

    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.duplicate_lines());

    assert!(ctrl.begin_close_window(&i18n));
    assert!(ctrl.close_question().is_some());
    assert!(ctrl.answer_close_question(CloseQuestionAnswer::Save, &i18n));
    assert!(ctrl.disk_save_question().is_some());

    assert!(ctrl.answer_disk_save_question(DiskSaveAnswer::Cancel, &i18n));
    assert!(ctrl.disk_save_question().is_none());
    assert!(!ctrl.quit_approved());
    assert!(ctrl.window_visible());
    assert!(read_all_string(&path).contains("theirs"));
    assert!(ctrl.disk_change_bar(&i18n).visible);

    assert!(ctrl.begin_close_window(&i18n));
    assert!(ctrl.answer_close_question(CloseQuestionAnswer::Save, &i18n));
    assert!(ctrl.disk_save_question().is_some());
    assert!(ctrl.answer_disk_save_question(DiskSaveAnswer::SaveOver, &i18n));
    ctrl.wait_for_writes();
    assert!(ctrl.quit_approved());
    assert_eq!(read_all_string(&path).matches("mine").count(), 2);
}

// parity: FileSessionPopupsTests::aFileGoneAfterItsBarKeepsTheBar
#[test]
fn a_file_gone_after_its_bar_keeps_the_bar() {
    let dir = TempDirGuard::new("gone-bar");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/gone.ass"), "mine");
    let doc = ctrl.open_file(&path).expect("open file");

    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.duplicate_lines());
    fs::remove_file(&path).expect("remove file");

    assert!(!ctrl.reload_target(&i18n));
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert_eq!(
        ctrl.store()
            .session(doc)
            .unwrap()
            .document()
            .lines()
            .count(),
        2
    );

    assert!(!ctrl.keep_mine(&i18n));
    assert!(ctrl.disk_change_bar(&i18n).visible);

    assert!(ctrl.save_subtitles(None, false, &i18n));
    assert!(ctrl.disk_save_question().is_some());
    assert!(!ctrl.answer_disk_save_question(DiskSaveAnswer::SaveOver, &i18n));
    assert!(ctrl.disk_save_question().is_none());
    ctrl.wait_for_writes();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(!path.exists());
}

// parity: FileSessionPopupsTests::aSaveAllThatDoesNotWriteTheFileLeavesItsBar
#[test]
fn a_save_all_that_does_not_write_the_file_leaves_its_bar() {
    let dir = TempDirGuard::new("save-all-readonly");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/locked.ass"), "mine");
    let doc = ctrl.open_file(&path).expect("open file");

    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);
    assert!(ctrl.duplicate_lines());

    let mut perms = fs::metadata(&path).expect("metadata").permissions();
    perms.set_readonly(true);
    fs::set_permissions(&path, perms).expect("set readonly");

    if OpenOptions::new().write(true).open(&path).is_ok() {
        set_file_writable(&path);
        return;
    }

    assert_eq!(ctrl.save_route_for(doc), SaveRoute::ReadOnly);
    assert!(ctrl.save_all_tabs(false, &i18n));
    assert!(ctrl.disk_save_question().is_none());
    let prompt = ctrl.read_only_prompt().expect("read-only prompt shown");
    assert!(prompt.visible);
    assert_eq!(prompt.text, "“locked.ass” is read-only.");
    assert!(ctrl.answer_read_only_prompt(ReadOnlyAnswer::Cancel));
    assert!(ctrl.read_only_prompt().is_none());
    assert!(ctrl.disk_change_bar(&i18n).visible);

    set_file_writable(&path);

    assert!(ctrl.save_subtitles(None, false, &i18n));
    assert!(ctrl.disk_save_question().is_some());
    assert!(ctrl.answer_disk_save_question(DiskSaveAnswer::Cancel, &i18n));
    assert!(ctrl.disk_save_question().is_none());
    assert!(read_all_string(&path).contains("theirs"));
}

fn save_over_for_an_mkv_load(
    dir: &TempDirGuard,
    path: &Path,
    i18n: &I18n,
    before_answer: impl FnOnce(),
) -> FileSessionPopupsController {
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    ctrl.open_file(path).expect("open file");
    assert!(ctrl.mkv_mut().begin_file(dir.file("none.mkv")));

    change_on_disk(path, "theirs");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(i18n).visible);
    assert!(ctrl.duplicate_lines());

    ctrl.mkv_mut().set_waiting_for_save(true);
    assert!(ctrl.save_subtitles(None, false, i18n));
    assert!(ctrl.disk_save_question().is_some());
    before_answer();
    assert!(ctrl.answer_disk_save_question(DiskSaveAnswer::SaveOver, i18n));
    ctrl
}

// parity: FileSessionPopupsTests::anMkvLoadGoesOnOnceTheSaveOverIsWritten
#[test]
fn an_mkv_load_goes_on_once_the_save_over_is_written() {
    let dir = TempDirGuard::new("mkv-written");
    let i18n = I18n::bundled();
    let path = write_ass(&dir.file("mkvwait/written.ass"), "mine");
    let mut ctrl = save_over_for_an_mkv_load(&dir, &path, &i18n, || {});

    assert!(ctrl.mkv().waiting_for_save());
    ctrl.wait_for_writes();
    assert!(!ctrl.mkv().waiting_for_save());
    assert_eq!(read_all_string(&path).matches("mine").count(), 2);
    assert!(ctrl.mkv().state_history().contains(&MkvLoadState::Reading));
}

// parity: FileSessionPopupsTests::anMkvLoadIsCancelledWhenAnotherTabIsChosenDuringTheSave
#[test]
fn an_mkv_load_is_cancelled_when_another_tab_is_chosen_during_the_save() {
    let dir = TempDirGuard::new("mkv-switched");
    let i18n = I18n::bundled();
    let path = write_ass(&dir.file("mkvwait/switched.ass"), "mine");
    let mut ctrl = save_over_for_an_mkv_load(&dir, &path, &i18n, || {});

    ctrl.add_page();
    ctrl.wait_for_writes();
    assert!(!ctrl.mkv().waiting_for_save());
    assert!(!ctrl.mkv().state_history().contains(&MkvLoadState::Reading));
}

// parity: FileSessionPopupsTests::anMkvLoadIsCancelledByWorkTheSaveDidNotCover
#[test]
fn an_mkv_load_is_cancelled_by_work_the_save_did_not_cover() {
    let dir = TempDirGuard::new("mkv-newer");
    let i18n = I18n::bundled();
    let path = write_ass(&dir.file("mkvwait/newer.ass"), "mine");
    let mut ctrl = save_over_for_an_mkv_load(&dir, &path, &i18n, || {});

    assert!(ctrl.duplicate_lines());
    ctrl.wait_for_writes();
    assert!(!ctrl.mkv().waiting_for_save());
    assert!(!ctrl.mkv().state_history().contains(&MkvLoadState::Reading));
    let target = ctrl.editing_target().unwrap();
    assert!(ctrl.store().session(target).unwrap().is_dirty());
}

// parity: FileSessionPopupsTests::anMkvLoadIsCancelledWhenTheSaveOverFails
#[test]
fn an_mkv_load_is_cancelled_when_the_save_over_fails() {
    let dir = TempDirGuard::new("mkv-fail");
    let i18n = I18n::bundled();
    let locked = dir.file("mkvlocked");
    let path = write_ass(&locked.join("failing.ass"), "mine");

    let skip_due_to_root = std::cell::Cell::new(false);
    let mut ctrl = save_over_for_an_mkv_load(&dir, &path, &i18n, || {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o555))
                .expect("lock parent dir");
            let probe = locked.join(".probe-writable");
            if File::create(&probe).is_ok() {
                let _ = fs::remove_file(&probe);
                skip_due_to_root.set(true);
            }
        }
        #[cfg(windows)]
        {
            let mut perms = fs::metadata(&path).expect("metadata").permissions();
            perms.set_readonly(true);
            fs::set_permissions(&path, perms).expect("set file readonly");
        }
    });

    if skip_due_to_root.get() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
        }
        ctrl.wait_for_writes();
        return;
    }

    assert!(ctrl.mkv().waiting_for_save());
    ctrl.wait_for_writes();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
    }
    #[cfg(windows)]
    set_file_writable(&path);

    assert!(!ctrl.mkv().waiting_for_save());
    assert!(ctrl.mkv().watched_documents().is_empty());
    assert!(!ctrl.mkv().state_history().contains(&MkvLoadState::Reading));
    let target = ctrl.editing_target().unwrap();
    assert!(ctrl.store().session(target).unwrap().is_dirty());
    assert!(read_all_string(&path).contains("theirs"));
}

// parity: FileSessionPopupsTests::saveAsEndsTheDiskChangeBar
#[test]
fn save_as_ends_the_disk_change_bar() {
    let dir = TempDirGuard::new("save-as");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/saveas.ass"), "mine");
    ctrl.open_file(&path).expect("open file");

    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    assert!(ctrl.disk_change_bar(&i18n).visible);

    let other = dir.file("disk/saveas-mine.ass");
    assert!(ctrl.save_as(None, other.clone()));
    assert!(!ctrl.disk_change_bar(&i18n).visible);
    ctrl.wait_for_writes();
    assert!(read_all_string(&other).contains("mine"));
    assert!(read_all_string(&path).contains("theirs"));
}

// parity: FileSessionPopupsTests::aRestoredSessionKeepsTheAutosavesOffered
#[test]
fn a_restored_session_keeps_the_autosaves_offered() {
    let dir = TempDirGuard::new("restored-autosaves");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    assert!(ctrl.home());

    {
        let offer = ctrl.startup_offer_mut();
        offer.names = vec!["kept.ass".to_owned()];
        offer.autosave_count = 1;
        offer.restorable = true;
        offer.kind = StartupOfferKind::Crash;
        offer.restoring = true;
    }

    ctrl.open_file(write_ass(&dir.file("restored/kept.ass"), "kept"))
        .expect("open kept.ass");
    ctrl.startup_offer_mut().session_restored();

    let bar = ctrl.startup_bar(&i18n);
    assert!(bar.visible);
    assert_eq!(ctrl.startup_offer().kind, StartupOfferKind::Crash);
    assert!(!bar.show_restore);
    assert!(bar.show_autosaves);

    {
        let offer = ctrl.startup_offer_mut();
        offer.restorable = true;
        offer.kind = StartupOfferKind::Ask;
    }
    ctrl.startup_offer_mut().session_restored();
    assert!(!ctrl.startup_bar(&i18n).visible);
}

// parity: FileSessionPopupsTests::aStartWithFilesOffersTheSessionInABar
#[test]
fn a_start_with_files_offers_the_session_in_a_bar() {
    let dir = TempDirGuard::new("start-with-files");
    let i18n = I18n::bundled();
    let recovery_dir = dir.file("Recovery");
    let mut settings = open_settings(&dir);
    let window = WindowId(0);

    {
        let mut before = FileSessionPopupsController::new(&recovery_dir, 0);
        before
            .open_file(write_ass(&dir.file("bar/last.ass"), "l"))
            .expect("open last.ass");
        before.save_last_session(true);
    }

    settings
        .set(ids::SESSION_RESTORE, 1_i64)
        .expect("set ask mode");
    let mut ctrl = FileSessionPopupsController::new(&recovery_dir, 1);
    ctrl.set_started_with_paths(true);
    ctrl.open_file(write_ass(&dir.file("bar/given.ass"), "g"))
        .expect("open given.ass");
    ctrl.start_session(Some(&settings), window);

    let bar = ctrl.startup_bar(&i18n);
    assert!(bar.visible);
    assert_eq!(bar.severity, InlineBarSeverity::Info);
    assert_eq!(bar.text, "Restore the last session (1 document)?");
    assert!(bar.show_restore);
    assert!(!bar.show_autosaves);
    assert_eq!(ctrl.tab_titles(&i18n), vec!["given.ass"]);

    assert!(ctrl.restore_startup_offer());
    assert_eq!(ctrl.tab_titles(&i18n), vec!["last.ass"]);
    assert!(!ctrl.startup_bar(&i18n).visible);
}

#[test]
fn inline_banner_bar_view_constructs_in_headless_gpui() {
    let dir = TempDirGuard::new("gpui-banner");
    let i18n = I18n::bundled();
    let mut ctrl = FileSessionPopupsController::new(dir.file("Recovery"), 0);
    let path = write_ass(&dir.file("disk/banner.ass"), "mine");
    ctrl.open_file(&path).expect("open file");
    change_on_disk(&path, "theirs");
    ctrl.check_external_change();
    let bar = ctrl.disk_change_bar(&i18n);

    hikari_test_support::run_headless(move |session| async move {
        session.update(|cx| {
            install_shell_globals(cx);
            let _view = cx.new(|_| InlineBannerBarView::from_disk_change(&bar));
        });
        Ok(())
    })
    .expect("headless gpui");
}
