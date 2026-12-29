use std::collections::BTreeSet;

use hikari_hotkeys::{
    CaptureRefusal, CustomShortcutKind, FIRST_SCRIPT_HOTKEY_ID, GLOBAL_CLOSE_WINDOW_ID,
    GLOBAL_QUIT_ID, GRID_FILTER_IGNORE_IN_ACTIONS_ID, Hotkey, HotkeyAnswer, HotkeyCapture,
    HotkeyKey, HotkeyList, HotkeyListOrder, HotkeyMap, HotkeyPress, HotkeyWindow,
    LEGACY_HOTKEY_ACTIONS, RawHotkeyKey, RegisteredMacroCommand, RegisteredPluginCommand,
    SavedScriptBinding, ScriptShortcutRegistry, accel_of_qt_keys, capture_press, default_hotkey,
    default_hotkeys, display_shortcut, hotkey_actions, hotkey_id_of, hotkey_lines, hotkey_name,
    hotkey_symbol, hotkey_window_name, hotkey_window_of, map_hotkey_now_conflict, qt_keys_of_accel,
    read_hotkey_lines, read_hotkey_lines_raw, text_field_owns_accel, wxk,
};

const SAVE_ID: i32 = 5000;
const HISTORY_ID: i32 = 5008;
const OPEN_ID: i32 = 5100;
const DUPLICATE_ID: i32 = 4527;

fn id_of(symbol: &str) -> i32 {
    hotkey_id_of(symbol).unwrap_or_else(|| panic!("missing hotkey symbol {symbol}"))
}

fn row_named<'a>(list: &'a HotkeyList, text: &str) -> &'a hikari_hotkeys::HotkeyListRow {
    let idx = list
        .find(text)
        .unwrap_or_else(|| panic!("missing row {text:?}"));
    list.row(idx)
}

fn press(key: i32, alt: bool, ctrl: bool, shift: bool) -> HotkeyPress {
    HotkeyPress {
        key,
        alt,
        ctrl,
        shift,
        only_ctrl: ctrl && !alt && !shift,
    }
}

#[test]
fn action_table_is_legacy_ids_and_the_migration_map() {
    let actions = hotkey_actions();
    assert!(actions.len() >= LEGACY_HOTKEY_ACTIONS);
    let mut seen_symbols = BTreeSet::new();
    let mut seen_ids = BTreeSet::new();
    for action in actions {
        assert!(
            seen_symbols.insert(action.symbol),
            "duplicate symbol {}",
            action.symbol
        );
        assert!(seen_ids.insert(action.id), "duplicate id {}", action.id);
        assert_eq!(hotkey_id_of(action.symbol), Some(action.id));
        assert_eq!(hotkey_symbol(action.id), Some(action.symbol));
    }
    assert_eq!(hotkey_id_of("NOT_A_SYMBOL"), None);
    assert_eq!(hotkey_symbol(FIRST_SCRIPT_HOTKEY_ID), None);
    assert_eq!(
        GRID_FILTER_IGNORE_IN_ACTIONS_ID,
        id_of("GRID_FILTER_IGNORE_IN_ACTIONS")
    );
    assert_eq!(GLOBAL_QUIT_ID, id_of("GLOBAL_QUIT"));
    assert_eq!(GLOBAL_CLOSE_WINDOW_ID, id_of("GLOBAL_CLOSE_WINDOW"));
    assert_eq!(id_of("GLOBAL_SAVE_SUBS"), SAVE_ID);
    assert_eq!(id_of("GLOBAL_HISTORY"), HISTORY_ID);
    assert_eq!(id_of("GRID_DUPLICATE_LINES"), DUPLICATE_ID);
}

#[test]
fn alt_f4_closes_the_window_and_exit_has_no_default() {
    assert_eq!(hotkey_name(GLOBAL_CLOSE_WINDOW_ID), Some("Close window"));
    assert_eq!(
        hotkey_window_of(GLOBAL_CLOSE_WINDOW_ID),
        HotkeyWindow::Global
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: GLOBAL_CLOSE_WINDOW_ID,
            window: HotkeyWindow::Global,
        }),
        "Alt-F4"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: GLOBAL_QUIT_ID,
            window: HotkeyWindow::Global,
        }),
        ""
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 4534,
            window: HotkeyWindow::Grid,
        }),
        "Ctrl-Q"
    );
    let mut list = HotkeyList::new(HotkeyMap::new());
    list.build(&default_hotkeys(), None, &HotkeyListOrder::default());
    assert_eq!(row_named(&list, "Global Close window").accel, "Alt-F4");
}

#[test]
fn only_close_window_can_take_alt_f4() {
    let alt_f4 = HotkeyPress {
        key: wxk::F4,
        alt: true,
        ctrl: false,
        shift: false,
        only_ctrl: false,
    };
    let alt_shift_f4 = HotkeyPress {
        key: wxk::F4,
        alt: true,
        ctrl: false,
        shift: true,
        only_ctrl: false,
    };
    assert_eq!(
        capture_press(&alt_f4, HotkeyWindow::Global, GLOBAL_CLOSE_WINDOW_ID),
        HotkeyCapture::Accepted("Alt-F4".to_owned())
    );
    assert_eq!(
        capture_press(&alt_shift_f4, HotkeyWindow::Global, GLOBAL_CLOSE_WINDOW_ID),
        HotkeyCapture::Accepted("Alt-Shift-F4".to_owned())
    );
    for command in [0, GLOBAL_QUIT_ID] {
        assert_eq!(
            capture_press(&alt_f4, HotkeyWindow::Global, command),
            HotkeyCapture::Refused(CaptureRefusal::ReservedAltF4)
        );
    }
    assert_eq!(
        capture_press(&alt_f4, HotkeyWindow::Video, 2001),
        HotkeyCapture::Refused(CaptureRefusal::ReservedAltF4)
    );
}

#[test]
fn types_follow_get_type() {
    assert_eq!(hotkey_window_of(1000), HotkeyWindow::Audio);
    assert_eq!(hotkey_window_of(1999), HotkeyWindow::Audio);
    assert_eq!(hotkey_window_of(2000), HotkeyWindow::Video);
    assert_eq!(hotkey_window_of(3000), HotkeyWindow::Editor);
    assert_eq!(hotkey_window_of(3119), HotkeyWindow::Editor);
    assert_eq!(hotkey_window_of(4001), HotkeyWindow::Grid);
    assert_eq!(hotkey_window_of(4560), HotkeyWindow::Grid);
    assert_eq!(hotkey_window_of(5000), HotkeyWindow::Global);
    assert_eq!(
        hotkey_window_of(FIRST_SCRIPT_HOTKEY_ID),
        HotkeyWindow::Global
    );
    assert_eq!(hotkey_window_name(HotkeyWindow::Grid), "Subtitles");
}

#[test]
fn stored_lines_are_save_hkeys() {
    let mut map = default_hotkeys();
    map.insert(
        HotkeyKey {
            id: SAVE_ID,
            window: HotkeyWindow::Grid,
        },
        Hotkey {
            name: "Save".to_owned(),
            accel: "F7".to_owned(),
        },
    );
    map.get_mut(&HotkeyKey {
        id: HISTORY_ID,
        window: HotkeyWindow::Global,
    })
    .unwrap()
    .accel
    .clear();
    map.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Script a.lua-1".to_owned(),
            accel: "Ctrl-K".to_owned(),
        },
    );
    map.insert(
        HotkeyKey {
            id: 7000,
            window: HotkeyWindow::Video,
        },
        Hotkey {
            name: String::new(),
            accel: "F12".to_owned(),
        },
    );
    map.insert(
        HotkeyKey {
            id: id_of("AUDIO_PLAY"),
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: String::new(),
            accel: "Ctrl-P".to_owned(),
        },
    );

    let main = hotkey_lines(&map, false);
    let audio = hotkey_lines(&map, true);
    assert_eq!(
        main.first().map(String::as_str),
        Some("AUDIO_PLAY G=Ctrl-P")
    );
    assert!(main.iter().any(|l| l == "GLOBAL_SAVE_SUBS G=Ctrl-S"));
    assert!(main.iter().any(|l| l == "GLOBAL_SAVE_SUBS S=F7"));
    assert!(main.iter().any(|l| l == "7000 V=F12"));
    assert!(main.iter().any(|l| l == "VIDEO_VOLUME_MINUS V=Num 0"));
    assert!(!main.iter().any(|l| l == "GLOBAL_HISTORY G="));
    assert!(main.iter().all(|l| !l.starts_with("Script")));
    assert_eq!(
        audio.first().map(String::as_str),
        Some("AUDIO_COMMIT_ALT A=G")
    );

    let mut read = HotkeyMap::new();
    read_hotkey_lines(&mut read, &main);
    read_hotkey_lines(&mut read, &audio);
    for (k, h) in &map {
        if !h.accel.is_empty() && k.id < FIRST_SCRIPT_HOTKEY_ID {
            assert_eq!(read[k].accel, h.accel, "key {k:?}");
        }
    }
    assert!(!read.contains_key(&HotkeyKey {
        id: HISTORY_ID,
        window: HotkeyWindow::Global,
    }));

    let odd = read_hotkey_lines_raw(
        &[
            "  GLOBAL_SAVE_SUBS G=Ctrl-K \r",
            "NOPE G=F1",
            "GLOBAL_UNDO X=F2",
            "GLOBAL_REDO G=",
            "Script a.lua-1=Ctrl-J",
            "5300 G=F6",
            "",
        ],
        cfg!(windows),
    );
    assert_eq!(odd.len(), 4);
    assert_eq!(
        odd[&RawHotkeyKey {
            id: SAVE_ID,
            window: Some(HotkeyWindow::Global),
        }]
            .accel,
        "Ctrl-K"
    );
    assert_eq!(
        odd[&RawHotkeyKey {
            id: 0,
            window: Some(HotkeyWindow::Global),
        }]
            .accel,
        "F1"
    );
    assert_eq!(
        odd[&RawHotkeyKey {
            id: id_of("GLOBAL_UNDO"),
            window: None,
        }]
            .accel,
        "F2"
    );
    assert_eq!(
        odd[&RawHotkeyKey {
            id: 5300,
            window: Some(HotkeyWindow::Global),
        }]
            .accel,
        "F6"
    );
}

#[test]
fn accelerator_text_becomes_qt_sequences() {
    assert_eq!(qt_keys_of_accel("Ctrl-Shift-O"), "Ctrl+Shift+O");
    assert_eq!(qt_keys_of_accel("Alt-Space"), "Alt+Space");
    assert_eq!(qt_keys_of_accel("Enter"), "Return");
    assert_eq!(qt_keys_of_accel("Shift-Enter"), "Shift+Return");
    assert_eq!(qt_keys_of_accel("Num Enter"), "Num+Enter");
    assert_eq!(qt_keys_of_accel("Num 0"), "Num+0");
    assert_eq!(qt_keys_of_accel("Num ."), "Num+.");
    assert_eq!(qt_keys_of_accel("Num +"), "Num++");
    assert_eq!(qt_keys_of_accel("Shift-Delete"), "Shift+Del");
    assert_eq!(qt_keys_of_accel("Ctrl-PgDn"), "Ctrl+PgDown");
    assert_eq!(qt_keys_of_accel("Ctrl-,"), "Ctrl+,");
    assert_eq!(qt_keys_of_accel("Ctrl--"), "Ctrl+-");
    assert_eq!(qt_keys_of_accel(";"), ";");
    assert_eq!(qt_keys_of_accel("Ctrl-F12"), "Ctrl+F12");
    assert_eq!(qt_keys_of_accel("Num -"), "-");
    assert_eq!(qt_keys_of_accel("Shift-Ctrl-X"), "Ctrl+Shift+X");
    assert_eq!(qt_keys_of_accel("Ctrl-Bogus"), "");
    assert_eq!(qt_keys_of_accel("Num |"), "");
    assert_eq!(qt_keys_of_accel(""), "");

    assert_eq!(accel_of_qt_keys("Ctrl+Shift+A"), "Ctrl-Shift-A");
    assert_eq!(accel_of_qt_keys("Shift+Alt+Ctrl+A"), "Alt-Ctrl-Shift-A");
    assert_eq!(accel_of_qt_keys("Return"), "Enter");
    assert_eq!(accel_of_qt_keys("Num+Enter"), "Num Enter");
    assert_eq!(accel_of_qt_keys("Num+0"), "Num 0");
    assert_eq!(accel_of_qt_keys("Num++"), "Num +");
    assert_eq!(accel_of_qt_keys("Ctrl++"), "Ctrl-+");
    assert_eq!(accel_of_qt_keys("Shift+Del"), "Shift-Delete");
    assert_eq!(accel_of_qt_keys("PgDown"), "PgDn");
    for stored in ["+", "Ctrl-+", "Num +", "Ctrl-Shift-Num +"] {
        assert_eq!(accel_of_qt_keys(stored), stored);
    }
    for a in [
        "Ctrl-Shift-O",
        "Alt-Space",
        "Enter",
        "Num 0",
        "Num Enter",
        "Ctrl-,",
        "F9",
        "Ctrl-PgUp",
    ] {
        assert_eq!(accel_of_qt_keys(&qt_keys_of_accel(a)), a);
    }
}

#[test]
fn mapping_window_reads_keys_as_on_key_press() {
    assert_eq!(
        capture_press(
            &press(wxk::SHIFT, false, false, true),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Ignored
    );
    assert_eq!(
        capture_press(
            &press(wxk::CONTROL, false, true, false),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Ignored
    );
    assert_eq!(
        capture_press(
            &press(b'K' as i32, true, true, true),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Accepted("Alt-Ctrl-Shift-K".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(b'K' as i32, false, false, false),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Refused(CaptureRefusal::NeedsModifier)
    );
    assert_eq!(
        capture_press(
            &press(b'K' as i32, false, false, false),
            HotkeyWindow::Editor,
            0
        ),
        HotkeyCapture::Refused(CaptureRefusal::NeedsModifier)
    );
    assert_eq!(
        capture_press(
            &press(wxk::SPACE, false, false, false),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Refused(CaptureRefusal::NeedsModifier)
    );
    assert_eq!(
        capture_press(
            &press(b'K' as i32, false, false, false),
            HotkeyWindow::Video,
            0
        ),
        HotkeyCapture::Accepted("K".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(b'K' as i32, false, false, false),
            HotkeyWindow::Grid,
            0
        ),
        HotkeyCapture::Accepted("K".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(wxk::F1 + 6, false, false, false),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Accepted("F7".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(wxk::NUMPAD0 + 3, false, false, false),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Accepted("Num 3".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(wxk::DELETE, false, false, false),
            HotkeyWindow::Global,
            0
        ),
        HotkeyCapture::Accepted("Delete".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(wxk::RETURN, false, false, false),
            HotkeyWindow::Editor,
            0
        ),
        HotkeyCapture::Accepted("Enter".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(b'V' as i32, false, true, false),
            HotkeyWindow::Video,
            0
        ),
        HotkeyCapture::Refused(CaptureRefusal::ReservedClipboard)
    );
    assert_eq!(
        capture_press(
            &press(b'Z' as i32, false, true, false),
            HotkeyWindow::Grid,
            0
        ),
        HotkeyCapture::Refused(CaptureRefusal::ReservedClipboard)
    );
    assert_eq!(
        capture_press(
            &press(b'V' as i32, false, true, true),
            HotkeyWindow::Grid,
            0
        ),
        HotkeyCapture::Accepted("Ctrl-Shift-V".to_owned())
    );
    assert_eq!(
        capture_press(&press(wxk::F4, true, false, false), HotkeyWindow::Video, 0),
        HotkeyCapture::Refused(CaptureRefusal::ReservedAltF4)
    );
    assert_eq!(
        capture_press(&press(wxk::F4, true, true, false), HotkeyWindow::Video, 0),
        HotkeyCapture::Accepted("Alt-Ctrl-F4".to_owned())
    );
    for ignored in [
        press(wxk::ESCAPE, false, false, false),
        press(b'#' as i32, false, true, false),
        press(b'a' as i32, false, true, false),
        press(0x0105, false, true, false),
        press(wxk::HOME + 62, false, true, false),
    ] {
        assert_eq!(
            capture_press(&ignored, HotkeyWindow::Video, 0),
            HotkeyCapture::Ignored
        );
    }
    assert_eq!(
        capture_press(
            &press(b';' as i32, false, false, false),
            HotkeyWindow::Video,
            0
        ),
        HotkeyCapture::Accepted(";".to_owned())
    );
    assert_eq!(
        capture_press(
            &press(b'`' as i32, false, true, false),
            HotkeyWindow::Video,
            0
        ),
        HotkeyCapture::Accepted("Ctrl-`".to_owned())
    );
}

#[test]
fn text_field_keeps_its_own_keys() {
    for a in [
        "Enter",
        "Delete",
        "Backspace",
        "Ctrl-Backspace",
        "Left",
        "Shift-Up",
        "Ctrl-Shift-Left",
        "Ctrl-A",
        "Ctrl-C",
        "Ctrl-V",
        "Ctrl-X",
        "Shift-Ctrl-Right",
    ] {
        assert!(text_field_owns_accel(a, true), "{a}");
    }
    for a in [
        "Ctrl-Enter",
        "Shift-Enter",
        "Ctrl-B",
        "Alt-Down",
        "Ctrl-Up",
        "Num 1",
        "Num Enter",
    ] {
        assert!(!text_field_owns_accel(a, true), "{a}");
    }
    assert!(text_field_owns_accel("Num 1", false));
    assert!(!text_field_owns_accel("Ctrl-Num 1", false));
}

#[test]
fn edits_rerun_the_search() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());
    let history = list.find("Global History").unwrap();
    list.search("global history", None);
    list.map(
        history,
        "Ctrl-Shift-J",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
        &live,
    );
    assert!(list.shown().contains(&history));
    assert_eq!(list.selection(), Some(history));
    list.search("ctrl-shift-j", None);
    assert!(list.shown().contains(&history));
    list.remove(history, &live);
    assert!(!list.shown().contains(&history));
    list.undo();
    assert!(list.shown().contains(&history));
    list.redo();
    assert!(!list.shown().contains(&history));
    list.undo();
    list.map(
        history,
        "Ctrl-Shift-K",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
        &live,
    );
    assert!(!list.shown().contains(&history));
}

#[test]
fn reset_delete_undo_redo() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());
    let history = list.find("Global History").unwrap();
    let open = list.find("Global Open subtitles…").unwrap();
    list.map(
        history,
        "Ctrl-Shift-J",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
        &live,
    );
    list.map(
        open,
        "Ctrl-Shift-J",
        HotkeyWindow::Global,
        HotkeyAnswer::Switch,
        &live,
    );
    assert_eq!(list.row(history).accel, "Ctrl-O");
    list.reset(history, &live);
    assert_eq!(list.row(history).accel, "Ctrl-Shift-H");
    list.reset(open, &live);
    assert_eq!(list.row(open).accel, "Ctrl-O");
    list.remove(open, &live);
    assert_eq!(list.row(open).accel, "");
    assert!(list.row(open).key_modified);
    assert_eq!(
        list.copy_map()[&HotkeyKey {
            id: OPEN_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        ""
    );
    list.undo();
    assert_eq!(list.row(open).accel, "Ctrl-O");
    list.undo();
    list.undo();
    assert_eq!(list.row(history).accel, "Ctrl-O");
    assert_eq!(list.row(open).accel, "Ctrl-Shift-J");
    list.redo();
    assert_eq!(list.row(history).accel, "Ctrl-Shift-H");
    list.undo();
    list.undo();
    list.undo();
    assert_eq!(list.row(history).accel, "Ctrl-Shift-H");
    assert_eq!(list.row(open).accel, "Ctrl-O");
    list.undo();
    assert_eq!(list.row(history).accel, "Ctrl-Shift-H");
    list.remove(history, &live);
    list.redo();
    assert_eq!(list.row(history).accel, "");
    assert_eq!(list.row(open).accel, "Ctrl-O");
    let save = list.find("Global Save").unwrap();
    list.map(save, "F7", HotkeyWindow::Video, HotkeyAnswer::Cancel, &live);
    list.undo();
    assert_eq!(list.find("Video Save"), None);
    let video_save = HotkeyKey {
        id: SAVE_ID,
        window: HotkeyWindow::Video,
    };
    assert!(!list.copy_map().contains_key(&video_save));
    list.redo();
    assert_eq!(list.copy_map()[&video_save].accel, "F7");
    list.undo();
    let committed = list.commit().expect("expected commit");
    assert!(!committed.contains_key(&video_save));
}

#[test]
fn a_chord_conflicts_in_any_modifier_order() {
    let live = default_hotkeys();
    let mut list = HotkeyList::new(HotkeyMap::new());
    list.build(&live, None, &HotkeyListOrder::default());
    let save = list.find("Global Save").unwrap();
    let source_control = list.find("Global Source control").unwrap();
    let global = HotkeyWindow::Global;

    assert!(
        list.map_conflict(save, "Alt-Ctrl-G", global, &live)
            .is_some()
    );
    assert!(map_hotkey_now_conflict(&live, SAVE_ID, "Alt-Ctrl-G", global).is_some());
    assert!(
        list.map_conflict(save, "Meta-Alt-Ctrl-G", global, &live)
            .is_none()
    );
    list.map(save, "Alt-Ctrl-G", global, HotkeyAnswer::SetAnyway, &live);
    assert_eq!(list.clashes(save), [source_control]);
}

#[test]
fn script_shortcut_registry_handles_defaults_conflicts_tombstones_and_disabled_plugins() {
    let built_ins = default_hotkeys();
    let mut reg = ScriptShortcutRegistry::new();
    reg.register_plugin_command(RegisteredPluginCommand {
        id: "plugin.hello.greet".to_owned(),
        title: "Greet".to_owned(),
        plugin_name: "Hello".to_owned(),
        default_key: Some("Ctrl+Alt+H".to_owned()),
    });
    reg.register_plugin_command(RegisteredPluginCommand {
        id: "plugin.hello.clashes_save".to_owned(),
        title: "Clashes Save".to_owned(),
        plugin_name: "Hello".to_owned(),
        default_key: Some("Ctrl+S".to_owned()),
    });
    reg.register_macro(RegisteredMacroCommand {
        id: "Script clean.lua-0".to_owned(),
        title: "Clean".to_owned(),
        script_name: "clean.lua".to_owned(),
        script_sha256: String::new(),
    });
    reg.load_saved(&[
        SavedScriptBinding {
            id: "Script clean.lua-0".to_owned(),
            window: HotkeyWindow::Grid,
            shortcut: "Ctrl-Num +".to_owned(),
        },
        SavedScriptBinding {
            id: "plugin.missing.old".to_owned(),
            window: HotkeyWindow::Global,
            shortcut: "Ctrl+Alt+9".to_owned(),
        },
    ]);
    reg.resolve(&built_ins);

    assert_eq!(
        reg.active_shortcut("plugin.hello.greet"),
        Some((HotkeyWindow::Global, "Alt-Ctrl-H"))
    );
    assert_eq!(reg.active_shortcut("plugin.hello.clashes_save"), None);
    assert!(
        reg.taken_defaults()["plugin.hello.clashes_save"]
            .owner
            .contains("Save")
    );
    assert_eq!(
        reg.active_shortcut("Script clean.lua-0"),
        Some((HotkeyWindow::Grid, "Ctrl-Num +"))
    );

    reg.clear_keys("plugin.hello.greet");
    reg.resolve(&built_ins);
    assert_eq!(reg.active_shortcut("plugin.hello.greet"), None);
    assert!(
        reg.saved_bindings()
            .iter()
            .any(|b| b.id == "plugin.hello.greet" && b.shortcut.is_empty())
    );

    let entries = reg.entries();
    let macros: Vec<_> = entries
        .iter()
        .filter(|e| e.kind == CustomShortcutKind::Macro)
        .collect();
    assert_eq!(macros.len(), 1);
    assert!(macros[0].allows_window_choice);
    let plugins: Vec<_> = entries
        .iter()
        .filter(|e| e.kind == CustomShortcutKind::Plugin)
        .collect();
    assert_eq!(plugins.len(), 3);
    assert!(plugins.iter().all(|e| !e.allows_window_choice));
    let missing = plugins
        .iter()
        .find(|e| e.id == "plugin.missing.old")
        .unwrap();
    assert!(missing.missing);

    let grouped = reg.commands_by_kind();
    assert!(!grouped.hotkeys.is_empty());
    assert_eq!(grouped.macros, vec!["Script clean.lua-0"]);
    assert_eq!(
        grouped.plugin_commands,
        vec!["plugin.hello.clashes_save", "plugin.hello.greet"]
    );
}

#[test]
fn legacy_script_shortcuts_never_replace_or_share_the_users_keys() {
    let saved = |id: &str, shortcut: &str| SavedScriptBinding {
        id: id.to_owned(),
        window: HotkeyWindow::Global,
        shortcut: shortcut.to_owned(),
    };
    let mut reg = ScriptShortcutRegistry::new();
    reg.load_saved(&[
        saved("Script mine.lua-0", "Ctrl-Shift-M"),
        saved("Script cleared.lua-0", ""),
    ]);
    let done = reg.import_legacy(
        "[HikariSub v0.0.1]\r\n\
         Script mine.lua-0=Ctrl-1\r\n\
         Script cleared.lua-0=Ctrl-Shift-K\r\n\
         Script free.lua-1=Alt-F5\r\n\
         Script same.lua-0=Shift-Ctrl-M\r\n\
         GLOBAL_SAVE_SUBS G=Ctrl-S\r\n",
    );
    assert_eq!((done.added, done.kept, done.skipped.len()), (2, 1, 1));
    assert!(done.skipped[0].starts_with("Script same.lua-0 ("));
    let kept: Vec<_> = reg
        .saved_bindings()
        .into_iter()
        .map(|s| (s.id, display_shortcut(&s.shortcut)))
        .collect();
    let named = |id: &str, keys: &str| (id.to_owned(), display_shortcut(keys));
    assert_eq!(
        kept,
        [
            named("Script cleared.lua-0", "Ctrl-Shift-K"),
            named("Script free.lua-1", "Alt-F5"),
            named("Script mine.lua-0", "Ctrl-Shift-M"),
        ]
    );
}
