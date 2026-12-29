use std::fs;

use crate::TempDir;
use hikari_hotkeys::{
    Hotkey, HotkeyKey, HotkeyMap, HotkeyWindow, accel_of_portable, default_hotkeys, hotkey_id_of,
    hotkey_lines, hotkey_name, read_hotkey_lines,
};
use hikari_settings::{
    AutomationHotkey, FileStorage, SettingValue, SettingsStorage, find_setting, ids,
};

fn id_of(symbol: &str) -> i32 {
    hotkey_id_of(symbol).unwrap_or_else(|| panic!("missing hotkey symbol {symbol}"))
}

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
        assert_eq!(bound.accel, accel_of_portable(keys), "{symbol}");
        assert_eq!(hotkey_name(id), Some(expected_name), "{symbol}");
    }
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
