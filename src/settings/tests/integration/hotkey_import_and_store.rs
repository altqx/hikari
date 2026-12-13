use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_hotkeys::{
    Hotkey, HotkeyImportDisposition, HotkeyKey, HotkeyMap, HotkeyWindow, VIDEO_PLAY_PAUSE_ID,
    accel_of_qt_keys, build_legacy_hotkey_import_plan, default_hotkeys, hotkey_ftl_id,
    hotkey_id_of, hotkey_lines, hotkey_name, read_hotkey_lines,
};
use hikari_i18n::I18n;
use hikari_settings::{
    AutomationHotkey, Defaults, FileStorage, FileStore, QtImportOptions, QtImportOutcome,
    SettingValue, SettingsStorage, UserFolder, WindowId, find_setting, ids, import_qt_profile,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-settings-hotkeys-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BUILD_HEADER: &str = "[Kainote v0.9.0.1500]\r\n";
const HOTKEYS_PATH: &str = "Config/Hotkeys.txt";

fn id_of(symbol: &str) -> i32 {
    hotkey_id_of(symbol).unwrap_or_else(|| panic!("missing hotkey symbol {symbol}"))
}

// parity: SettingsImport.RetiredConversionShortcutsAreDroppedWithANotice
#[test]
fn retired_conversion_shortcuts_are_dropped_with_a_notice() {
    let text = format!(
        "{BUILD_HEADER}\
GLOBAL_CONVERT_TO_ASS G=F9\r\n\
GLOBAL_CONVERT_TO_SRT G=F8\r\n\
GLOBAL_CONVERT_TO_TMP G=Ctrl-F12\r\n\
GLOBAL_CONVERT_TO_MDVD G=F10\r\n\
GLOBAL_CONVERT_TO_MPL2 G=F11\r\n\
GLOBAL_SAVE_SUBS G=Ctrl-S\r\n"
    );
    let plan = build_legacy_hotkey_import_plan(HOTKEYS_PATH, &text, &default_hotkeys(), true);
    let ass = plan.row("shortcut:GLOBAL_CONVERT_TO_ASS:G").unwrap();
    assert_eq!(ass.disposition, HotkeyImportDisposition::Retired);
    assert!(ass.reason.contains("Save as"), "{}", ass.reason);
    for symbol in [
        "GLOBAL_CONVERT_TO_SRT",
        "GLOBAL_CONVERT_TO_TMP",
        "GLOBAL_CONVERT_TO_MDVD",
        "GLOBAL_CONVERT_TO_MPL2",
    ] {
        let row = plan.row(&format!("shortcut:{symbol}:G")).unwrap();
        assert_eq!(
            row.disposition,
            HotkeyImportDisposition::Retired,
            "{symbol}"
        );
        assert!(row.reason.contains("Export as"), "{}", row.reason);
    }
    assert_ne!(
        plan.row("shortcut:GLOBAL_SAVE_SUBS:G").unwrap().disposition,
        HotkeyImportDisposition::Retired
    );
}

// parity: SettingsImport.ShortHotkeyFileImportsItsValidBindings
#[test]
fn short_hotkey_file_imports_its_valid_bindings() {
    let text = format!(
        "{BUILD_HEADER}\
GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n\
GRID_DUPLICATE_LINES S=Ctrl-D\r\n\
NOT_AN_ACTION G=Ctrl-K\r\n\
GLOBAL_UNDO G=\r\n"
    );
    let plan = build_legacy_hotkey_import_plan(HOTKEYS_PATH, &text, &default_hotkeys(), true);
    let file = plan.row("file:Config/Hotkeys.txt").unwrap();
    assert_eq!(file.disposition, HotkeyImportDisposition::Read);
    assert!(file.reason.contains("C04-short-file"), "{}", file.reason);

    let save = plan.row("shortcut:GLOBAL_SAVE_SUBS:G").unwrap();
    assert_eq!(save.disposition, HotkeyImportDisposition::Change);
    assert_eq!(save.current.as_deref(), Some("Ctrl-S"));
    assert_eq!(save.value.as_deref(), Some("Ctrl-Alt-S"));
    assert!(save.proposed_import);

    let dup = plan.row("shortcut:GRID_DUPLICATE_LINES:S").unwrap();
    assert_eq!(dup.disposition, HotkeyImportDisposition::Unchanged);

    let unknown = plan.row("record:Config/Hotkeys.txt:4").unwrap();
    assert_eq!(unknown.disposition, HotkeyImportDisposition::Unresolved);
    assert_eq!(unknown.raw, "NOT_AN_ACTION G=Ctrl-K");

    let blank = plan.row("record:Config/Hotkeys.txt:5").unwrap();
    assert_eq!(blank.disposition, HotkeyImportDisposition::Unresolved);
    assert!(
        blank.reason.contains("no proof of unbinding"),
        "{}",
        blank.reason
    );
}

// parity: SettingsImport.EmptyAndMalformedHotkeyFiles
#[test]
fn empty_and_malformed_hotkey_files() {
    let empty = build_legacy_hotkey_import_plan(HOTKEYS_PATH, "", &default_hotkeys(), true);
    assert_eq!(
        empty.row("file:Config/Hotkeys.txt").unwrap().disposition,
        HotkeyImportDisposition::Unresolved
    );
    assert!(empty.rows.iter().all(|r| !r.proposed_import));

    let no_header = build_legacy_hotkey_import_plan(
        HOTKEYS_PATH,
        "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n",
        &default_hotkeys(),
        true,
    );
    assert_eq!(
        no_header
            .row("file:Config/Hotkeys.txt")
            .unwrap()
            .disposition,
        HotkeyImportDisposition::Unresolved
    );
    assert_eq!(
        no_header
            .row("record:Config/Hotkeys.txt:1")
            .unwrap()
            .disposition,
        HotkeyImportDisposition::Unresolved
    );
    assert!(no_header.rows.iter().all(|r| !r.proposed_import));

    let mixed_text = format!(
        "{BUILD_HEADER}\
GLOBAL_SAVE_SUBS X=Ctrl-Alt-S\r\n\
GLOBAL_UNDO G=Ctrl-Bogus\r\n\
5000 S=Ctrl-Alt-W\r\n"
    );
    let mixed =
        build_legacy_hotkey_import_plan(HOTKEYS_PATH, &mixed_text, &default_hotkeys(), true);
    let bad_window = mixed.row("record:Config/Hotkeys.txt:2").unwrap();
    assert_eq!(bad_window.disposition, HotkeyImportDisposition::Unresolved);
    assert!(
        bad_window.reason.contains("no window letter"),
        "{}",
        bad_window.reason
    );
    let invalid = mixed.row("shortcut:GLOBAL_UNDO:G").unwrap();
    assert_eq!(invalid.disposition, HotkeyImportDisposition::Unresolved);
    assert!(invalid.reason.contains("\"Bogus\""), "{}", invalid.reason);
    assert_eq!(
        mixed
            .row("shortcut:GLOBAL_SAVE_SUBS:S")
            .unwrap()
            .value
            .as_deref(),
        Some("Ctrl-Alt-W")
    );
}

// parity: SettingsStoreTests::hotkeysStoreOnlyTheirChanges
#[test]
fn hotkeys_store_only_their_changes() {
    let tmp = TempDir::new("store-diff-only");
    let mut map = default_hotkeys();
    map.insert(
        HotkeyKey {
            id: id_of("GLOBAL_SAVE_SUBS"),
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Save".to_owned(),
            accel: "Ctrl-Shift-W".to_owned(),
        },
    );
    map.remove(&HotkeyKey {
        id: id_of("GLOBAL_UNDO"),
        window: HotkeyWindow::Global,
    });
    map.insert(
        HotkeyKey {
            id: id_of("GLOBAL_SAVE_SUBS"),
            window: HotkeyWindow::Grid,
        },
        Hotkey {
            name: "Save".to_owned(),
            accel: "F7".to_owned(),
        },
    );
    map.insert(
        HotkeyKey {
            id: id_of("AUDIO_COMMIT"),
            window: HotkeyWindow::Audio,
        },
        Hotkey {
            name: "Apply changes".to_owned(),
            accel: "Num Enter".to_owned(),
        },
    );

    let main_lines = hotkey_lines(&map, false);
    let audio_lines = hotkey_lines(&map, true);
    let macros = vec![
        String::from("Script Karaoke Templater-Apply\tCtrl+Alt+K\t\tApply"),
        String::from("Script b.lua-0\tF9\tgrid\tB macro"),
    ];

    let hotkeys_def = find_setting(ids::SHORTCUTS_HOTKEYS).unwrap();
    let audio_def = find_setting(ids::SHORTCUTS_AUDIO_HOTKEYS).unwrap();
    let auto_def = find_setting(ids::SHORTCUTS_AUTOMATION_MACROS).unwrap();

    {
        let mut storage = FileStorage::open(tmp.path());
        storage.write(hotkeys_def, SettingValue::List(main_lines.clone()));
        storage.write(audio_def, SettingValue::List(audio_lines.clone()));
        storage.write(auto_def, SettingValue::List(macros.clone()));
        assert!(storage.flush());
    }

    let text = fs::read_to_string(tmp.path().join("hotkeys.toml")).unwrap();
    assert!(text.starts_with("version = 1\n"));
    assert!(text.contains("GLOBAL_SAVE_SUBS = \"Ctrl+Shift+W\"  # Save\n"));
    assert!(text.contains("GLOBAL_UNDO = \"\"  # Undo\n"));
    assert!(text.contains("\n[grid]\nGLOBAL_SAVE_SUBS = \"F7\"  # Save\n"));
    assert!(text.contains("\n[audio]\nAUDIO_COMMIT = \"Num+Enter\"  # Apply changes\n"));
    assert!(!text.contains("GLOBAL_REDO"));

    let mut again = FileStorage::open(tmp.path());
    let mut read = HotkeyMap::new();
    let Some(SettingValue::List(read_main)) = again.read(hotkeys_def) else {
        panic!("expected main hotkeys");
    };
    let Some(SettingValue::List(read_audio)) = again.read(audio_def) else {
        panic!("expected audio hotkeys");
    };
    read_hotkey_lines(&mut read, &read_main);
    read_hotkey_lines(&mut read, &read_audio);

    let mut expected = HotkeyMap::new();
    read_hotkey_lines(&mut expected, &main_lines);
    read_hotkey_lines(&mut expected, &audio_lines);
    assert_eq!(read, expected);
    assert_eq!(again.read(auto_def), Some(SettingValue::List(macros)));

    again.write(
        hotkeys_def,
        SettingValue::List(hotkey_lines(&default_hotkeys(), false)),
    );
    assert!(again.read(hotkeys_def).is_none());
    assert!(again.read(audio_def).is_some());
}

// parity: SettingsStoreTests::hotkeysFileFromBeforeTheShortcutRenamesKeepsItsBindings
#[test]
fn hotkeys_file_from_before_the_shortcut_renames_keeps_its_bindings() {
    let tmp = TempDir::new("store-before-renames");
    fs::write(
        tmp.path().join("hotkeys.toml"),
        "version = 1\n\
\n[global]\n\
GLOBAL_OPEN_ASS_PROPERTIES = \"Ctrl+Alt+F2\"  # ASS file properties\n\
GLOBAL_OPEN_AUTO_SAVE = \"Ctrl+Alt+F3\"  # Open auto save\n\
\n[editor]\n\
EDITBOX_CHANGE_FONT = \"Ctrl+Alt+F4\"  # Font selection\n\
\n[audio]\n\
AUDIO_COMMIT = \"Ctrl+Alt+F5\"  # Commit\n\
AUDIO_COMMIT_ALT = \"Ctrl+Alt+F6\"  # Commit alt\n",
    )
    .unwrap();

    let storage = FileStorage::open(tmp.path());
    let mut read = HotkeyMap::new();
    if let Some(SettingValue::List(lines)) =
        storage.read(find_setting(ids::SHORTCUTS_HOTKEYS).unwrap())
    {
        read_hotkey_lines(&mut read, &lines);
    }
    if let Some(SettingValue::List(lines)) =
        storage.read(find_setting(ids::SHORTCUTS_AUDIO_HOTKEYS).unwrap())
    {
        read_hotkey_lines(&mut read, &lines);
    }

    for (symbol, window, keys, expected_name) in [
        (
            "GLOBAL_OPEN_ASS_PROPERTIES",
            HotkeyWindow::Global,
            "Ctrl+Alt+F2",
            "Script properties",
        ),
        (
            "GLOBAL_OPEN_AUTO_SAVE",
            HotkeyWindow::Global,
            "Ctrl+Alt+F3",
            "Open autosave…",
        ),
        (
            "EDITBOX_CHANGE_FONT",
            HotkeyWindow::Editor,
            "Ctrl+Alt+F4",
            "Choose font…",
        ),
        (
            "AUDIO_COMMIT",
            HotkeyWindow::Audio,
            "Ctrl+Alt+F5",
            "Apply changes",
        ),
        (
            "AUDIO_COMMIT_ALT",
            HotkeyWindow::Audio,
            "Ctrl+Alt+F6",
            "Apply changes alt",
        ),
    ] {
        let id = id_of(symbol);
        let bound = read
            .get(&HotkeyKey { id, window })
            .unwrap_or_else(|| panic!("missing {symbol}"));
        assert_eq!(bound.accel, accel_of_qt_keys(keys), "{symbol}");
        assert_eq!(hotkey_name(id), Some(expected_name), "{symbol}");
    }
}

// parity: SettingsImportTests::noAudioShortcutsStayThroughAnImport
#[test]
fn no_audio_shortcuts_stay_through_an_import() {
    let tmp = TempDir::new("no-audio-shortcuts-import");
    let source = tmp.path().join("source");
    let target_root = tmp.path().join("target");
    let target_cache = tmp.path().join("cache");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&target_root).unwrap();

    fs::write(
        source.join("settings.toml"),
        "version = 1\n\n[grid]\nfont = \"Arial\"\n",
    )
    .unwrap();
    fs::write(
        source.join("hotkeys.toml"),
        "version = 1\n\n[global]\nGLOBAL_SAVE_SUBS = \"Ctrl+Alt+S\"\n",
    )
    .unwrap();

    let audio_def = find_setting(ids::SHORTCUTS_AUDIO_HOTKEYS).unwrap();
    {
        let mut storage = FileStorage::open(&target_root);
        storage.write(audio_def, SettingValue::List(Vec::new()));
        assert!(storage.read(audio_def).is_some());
        assert!(storage.flush());
    }

    let opts = QtImportOptions::new(source, UserFolder::new(target_root.clone(), target_cache));
    let report = import_qt_profile(&opts);
    assert_eq!(report.outcome, QtImportOutcome::Imported);

    let reloaded = FileStore::open(&target_root, Defaults::default());
    assert_eq!(reloaded.text(ids::GRID_FONT, WindowId(0)), "Arial");
    assert_eq!(
        reloaded.files().read(audio_def),
        Some(SettingValue::List(Vec::new()))
    );
}

#[test]
fn automation_hotkey_sha256_and_clear_tombstone_round_trip() {
    let tmp = TempDir::new("automation-sha256-tombstone");
    let entries = vec![
        AutomationHotkey {
            id: "Script karaoke.lua-0".to_owned(),
            shortcut: "Ctrl+Alt+K".to_owned(),
            window: "grid".to_owned(),
            name: "Apply".to_owned(),
            script_sha256: "deadbeef1234".to_owned(),
        },
        AutomationHotkey {
            id: "plugin.hello.greet".to_owned(),
            shortcut: String::new(),
            window: String::new(),
            name: "Greet".to_owned(),
            script_sha256: String::new(),
        },
    ];
    {
        let mut storage = FileStorage::open(tmp.path());
        storage.set_automation_hotkeys(&entries);
        assert!(storage.flush());
    }

    let reopened = FileStorage::open(tmp.path());
    let loaded = reopened.automation_hotkeys();
    assert_eq!(loaded.len(), 2);
    let macro_row = loaded
        .iter()
        .find(|m| m.id == "Script karaoke.lua-0")
        .unwrap();
    assert_eq!(macro_row.shortcut, "Ctrl+Alt+K");
    assert_eq!(macro_row.window, "grid");
    assert_eq!(macro_row.name, "Apply");
    assert_eq!(macro_row.script_sha256, "deadbeef1234");
    let cleared = loaded
        .iter()
        .find(|m| m.id == "plugin.hello.greet")
        .unwrap();
    assert!(cleared.shortcut.is_empty());
    assert_eq!(cleared.name, "Greet");
    assert!(cleared.script_sha256.is_empty());
}

// parity: CommandNamesTests::namesAreTranslatedInTheirContexts
#[test]
fn names_are_translated_in_their_contexts() {
    let play_ftl = hotkey_ftl_id(VIDEO_PLAY_PAUSE_ID).expect("VIDEO_PLAY_PAUSE FTL ID");
    let crosshair_id = hotkey_id_of("VIDEO_TOOL_CROSSHAIR").expect("VIDEO_TOOL_CROSSHAIR id");
    let crosshair_ftl = hotkey_ftl_id(crosshair_id).expect("VIDEO_TOOL_CROSSHAIR FTL ID");
    assert_eq!(play_ftl, "hotkeys-play-or-pause");
    assert_eq!(crosshair_ftl, "hotkeys-position-pointer");
    assert_eq!(HotkeyWindow::Video.display_name(), "Video");

    let dir = TempDir::new("command-name-contexts");
    let write_ftl = |rel: &str, content: &str| {
        let path = dir.path().join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create locale dir");
        }
        fs::write(path, content).expect("write ftl");
    };
    write_ftl(
        "en/hotkeys.ftl",
        "hotkeys-play-or-pause = Play or pause\n\
         hotkeys-video = Video\n\
         hotkeys-position-pointer = Position pointer\n",
    );
    write_ftl(
        "en/visual-tools.ftl",
        "visual-tools-position-pointer = Position pointer\n\
         visual-tools-show-grid = Show grid\n",
    );
    write_ftl(
        "pl/hotkeys.ftl",
        "hotkeys-play-or-pause = [Play or pause]\n\
         hotkeys-video = [Video]\n\
         hotkeys-position-pointer = [Position pointer]\n",
    );
    write_ftl(
        "ko-KR/visual-tools.ftl",
        "visual-tools-position-pointer = [Position pointer]\n\
         visual-tools-show-grid = [Show grid]\n",
    );

    let mut i18n = I18n::from_dir(dir.path()).expect("load context test catalog");

    assert!(i18n.set_language("pl"));
    assert_eq!(i18n.get(play_ftl).as_ref(), "[Play or pause]");
    assert_eq!(i18n.get("hotkeys-video").as_ref(), "[Video]");
    assert_eq!(i18n.get(crosshair_ftl).as_ref(), "[Position pointer]");
    assert_eq!(
        i18n.get("visual-tools-position-pointer").as_ref(),
        "Position pointer"
    );
    assert_eq!(i18n.get("visual-tools-show-grid").as_ref(), "Show grid");

    assert!(i18n.set_language("ko-KR"));
    assert_eq!(
        i18n.get("visual-tools-position-pointer").as_ref(),
        "[Position pointer]"
    );
    assert_eq!(i18n.get("visual-tools-show-grid").as_ref(), "[Show grid]");
    assert_eq!(i18n.get(play_ftl).as_ref(), "Play or pause");
    assert_eq!(i18n.get("hotkeys-video").as_ref(), "Video");
    assert_eq!(i18n.get(crosshair_ftl).as_ref(), "Position pointer");

    let mut bundled = I18n::bundled();
    assert_eq!(bundled.get(play_ftl).as_ref(), "Play or pause");
    assert_eq!(bundled.get("hotkeys-video").as_ref(), "Video");
    assert_eq!(
        bundled.get("visual-tools-position-pointer").as_ref(),
        "Position pointer"
    );
    assert_eq!(bundled.get("visual-tools-show-grid").as_ref(), "Show grid");

    assert!(bundled.set_language("pl"));
    assert_ne!(bundled.get(play_ftl).as_ref(), "Play or pause");
    assert_ne!(bundled.get("hotkeys-video").as_ref(), "Video");
    assert_ne!(
        bundled.get("visual-tools-position-pointer").as_ref(),
        "Position pointer"
    );
    assert_ne!(bundled.get("visual-tools-show-grid").as_ref(), "Show grid");
}
