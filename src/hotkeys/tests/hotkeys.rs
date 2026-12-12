use std::collections::BTreeSet;

use hikari_hotkeys::{
    CaptureRefusal, CustomShortcutKind, FIRST_SCRIPT_HOTKEY_ID, GLOBAL_CLOSE_WINDOW_ID,
    GLOBAL_QUIT_ID, GRID_FILTER_IGNORE_IN_ACTIONS_ID, HOTKEY_WINDOWS, HiddenBlockState, Hotkey,
    HotkeyAnswer, HotkeyCapture, HotkeyFilterMode, HotkeyKey, HotkeyList, HotkeyListOrder,
    HotkeyMap, HotkeyPress, HotkeySourceFilter, HotkeyWindow, LEGACY_HOTKEY_ACTIONS, RawHotkeyKey,
    RegisteredMacroCommand, RegisteredPluginCommand, SavedScriptBinding, ScriptShortcutRegistry,
    accel_of_qt_keys, capture_press, default_hotkey, default_hotkeys, drop_retired_hotkeys,
    hotkey_actions, hotkey_id_of, hotkey_label_number, hotkey_lines, hotkey_name, hotkey_names,
    hotkey_order, hotkey_symbol, hotkey_window_name, hotkey_window_of, invalid_hotkey_key,
    is_plugin_command, is_retired_hotkey, load_default_hotkeys, map_hotkey_now,
    map_hotkey_now_conflict, qt_keys_of_accel, read_hotkey_lines, read_hotkey_lines_for_platform,
    read_hotkey_lines_raw, text_field_owns_accel, wxk,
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

// parity: Hotkeys.ActionTableIsLegacyIdsAndTheMigrationMap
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

// parity: Hotkeys.TheOneOffHideAndTheSelectionFilterHaveTheirOwnNames
#[test]
fn the_one_off_hide_and_the_selection_filter_have_their_own_names() {
    assert_eq!(hotkey_id_of("GRID_HIDE_SELECTED"), Some(4535));
    assert_eq!(hotkey_id_of("GRID_FILTER_BY_SELECTIONS"), Some(4538));
    assert_eq!(hotkey_name(4535), Some("Hide selected lines now"));
    assert_eq!(hotkey_name(4538), Some("Filter hides selected lines"));
}

// parity: Hotkeys.AltF4ClosesTheWindowAndExitHasNoDefault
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

// parity: Hotkeys.OnlyCloseWindowCanTakeAltF4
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

// parity: Hotkeys.TypesFollowGetType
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

// parity: Hotkeys.StoredLinesAreSaveHkeys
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

// parity: Hotkeys.AcceleratorTextBecomesQtSequences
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

// parity: Hotkeys.MappingWindowReadsKeysAsOnKeyPress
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

// parity: Hotkeys.TextFieldKeepsItsOwnKeys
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

// parity: Hotkeys.ListFollowsTheShortcutOrder
#[test]
fn list_follows_the_shortcut_order() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    let order = HotkeyListOrder {
        menu: vec![SAVE_ID, OPEN_ID, SAVE_ID, FIRST_SCRIPT_HOTKEY_ID],
        name_less: None,
    };
    list.build(&live, None, &order);
    let mut expected = vec![
        HotkeyKey {
            id: SAVE_ID,
            window: HotkeyWindow::Global,
        },
        HotkeyKey {
            id: OPEN_ID,
            window: HotkeyWindow::Global,
        },
    ];
    let names = hotkey_names();
    for window in HotkeyWindow::ALL {
        let mut ids: Vec<i32> = hotkey_order(window).to_vec();
        for &id in names.keys() {
            if hotkey_window_of(id) == window {
                ids.push(id);
            }
        }
        for id in ids {
            let key = HotkeyKey { id, window };
            if !expected.contains(&key) {
                expected.push(key);
            }
        }
    }
    let rows: Vec<HotkeyKey> = (0..list.row_count()).map(|i| list.row(i).key).collect();
    assert_eq!(rows, expected);
    assert_eq!(row_named(&list, "Global Quick fix").accel, "Alt-Enter");
    assert_eq!(
        row_named(&list, "Global Previous subtitle boundary").accel,
        "Ctrl-Shift-Left"
    );
    assert_eq!(
        row_named(&list, "Global Next subtitle boundary").accel,
        "Ctrl-Shift-Right"
    );
    assert_eq!(row_named(&list, "Global Zoom out").accel, "Ctrl-Num -");
    assert_eq!(row_named(&list, "Global Zoom in").accel, "Ctrl-Num +");
    assert_eq!(row_named(&list, "Global Jump to").accel, "Ctrl-G");
    assert_eq!(row_named(&list, "Global Full screen typesetting").accel, "");
    assert_eq!(row_named(&list, "Global Attachments…").accel, "");
    assert_eq!(row_named(&list, "Global Close tab").accel, "Ctrl-W");
    assert_eq!(
        row_named(
            &list,
            "Video Full screen bar: when the pointer moves / always / never"
        )
        .accel,
        "Tab"
    );
    assert_eq!(row_named(&list, "Audio Tap to time").accel, "Y");
    assert_eq!(row_named(&list, "Audio Go to selection start").accel, "");
}

// parity: Hotkeys.EveryNamedCommandHasAPlaceInTheShortcutOrder
#[test]
fn every_named_command_has_a_place_in_the_shortcut_order() {
    let names = hotkey_names();
    for window in HotkeyWindow::ALL {
        let order = hotkey_order(window);
        let placed: BTreeSet<i32> = order.iter().copied().collect();
        assert_eq!(placed.len(), order.len(), "{window:?}");
        for &id in order {
            assert_eq!(hotkey_window_of(id), window, "id {id}");
        }
        if window == HotkeyWindow::Global {
            continue;
        }
        for (&id, name) in &names {
            if hotkey_window_of(id) == window {
                assert!(placed.contains(&id), "{window:?} {id} {name}");
            }
        }
    }
}

// parity: Hotkeys.MacroRowsFollowTheNamedRowsByName
#[test]
fn macro_rows_follow_the_named_rows_by_name() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let mut live = default_hotkeys();
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Script b.lua-0".to_owned(),
            accel: "Ctrl-Alt-B".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID + 1,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Script a.lua-0".to_owned(),
            accel: String::new(),
        },
    );
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID + 2,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "script A.lua-0".to_owned(),
            accel: String::new(),
        },
    );
    let order = HotkeyListOrder {
        menu: Vec::new(),
        name_less: Some(Box::new(|a, b| {
            a.to_ascii_lowercase() < b.to_ascii_lowercase()
        })),
    };
    list.build(&live, None, &order);
    let first = list.find("Global Script a.lua-0").unwrap();
    assert!(first > 0);
    assert!(hotkey_name(list.row(first - 1).key.id).is_some());
    assert_eq!(list.row(first + 1).text, "Global script A.lua-0");
    assert_eq!(list.row(first + 2).text, "Global Script b.lua-0");
    assert_eq!(list.row(first + 3).key.window, HotkeyWindow::Grid);
}

// parity: Hotkeys.AutomationAndPluginsFiltersSplitTheScriptRows
#[test]
fn automation_and_plugins_filters_split_the_script_rows() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let mut live = default_hotkeys();
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Script macro.lua-0".to_owned(),
            accel: "Ctrl-Alt-M".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID + 1,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "plugin.com.example.hello.greet".to_owned(),
            accel: "Ctrl-Alt-H".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID + 2,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "plugin.com.example.hello.spin".to_owned(),
            accel: String::new(),
        },
    );
    list.build(&live, None, &HotkeyListOrder::default());

    list.filter(HotkeyFilterMode::Automation);
    let auto_names: Vec<&str> = list
        .shown()
        .into_iter()
        .map(|i| list.row(i).name.as_str())
        .collect();
    assert_eq!(auto_names, vec!["Script macro.lua-0"]);

    list.filter(HotkeyFilterMode::Plugins);
    let plugin_rows = list.shown();
    let plugin_names: Vec<&str> = plugin_rows
        .iter()
        .map(|&i| list.row(i).name.as_str())
        .collect();
    assert_eq!(
        plugin_names,
        vec![
            "plugin.com.example.hello.greet",
            "plugin.com.example.hello.spin"
        ]
    );
    assert!(!list.map_offers_windows(plugin_rows[0]));
    assert!(is_plugin_command("plugin.a.b"));
    assert!(!is_plugin_command("Script plugin.lua-0"));
}

// parity: Hotkeys.FilterModesAndSelection
#[test]
fn filter_modes_and_selection() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());

    let total = list.row_count();
    let bound_count = live.values().filter(|h| !h.accel.is_empty()).count();
    list.filter(HotkeyFilterMode::SetShortcuts);
    assert_eq!(list.shown().len(), bound_count);

    let grid_named = hotkey_names()
        .keys()
        .filter(|&&id| hotkey_window_of(id) == HotkeyWindow::Grid)
        .count();
    list.filter(HotkeyFilterMode::Grid);
    assert_eq!(list.shown().len(), grid_named);

    list.filter(HotkeyFilterMode::Audio);
    assert_eq!(list.shown().len(), 31);

    list.filter(HotkeyFilterMode::Video);
    assert_eq!(
        list.row(list.selection().unwrap()).key.window,
        HotkeyWindow::Video
    );
    list.select_shown(Some(2));
    assert_eq!(list.selection(), Some(list.shown()[2]));

    list.filter(HotkeyFilterMode::SetShortcuts);
    let first = list.selection().unwrap();
    list.remove(first, &live);
    assert_eq!(list.shown().len(), bound_count);
    assert_eq!(list.row(first).accel, "");
    list.filter(HotkeyFilterMode::SetShortcuts);
    assert_eq!(list.shown().len(), bound_count - 1);
    list.filter(HotkeyFilterMode::All);
    assert_eq!(list.shown().len(), total);
}

// parity: Hotkeys.SourceAndConflictsFilters
#[test]
fn source_and_conflicts_filters() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let mut live = default_hotkeys();
    let globals: Vec<HotkeyKey> = live
        .iter()
        .filter(|(k, h)| {
            k.window == HotkeyWindow::Global && !h.accel.is_empty() && k.id < FIRST_SCRIPT_HOTKEY_ID
        })
        .map(|(k, _)| *k)
        .collect();
    assert!(globals.len() >= 2);
    let kept = globals[0];
    let moved = globals[1];
    let kept_accel = live[&kept].accel.clone();
    live.get_mut(&moved).unwrap().accel = kept_accel;
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Script macro.lua-0".to_owned(),
            accel: "Ctrl-Alt-M".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID + 1,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "plugin.com.example.hello.greet".to_owned(),
            accel: "Ctrl-Alt-H".to_owned(),
        },
    );
    list.build(&live, None, &HotkeyListOrder::default());

    let row_of = |list: &HotkeyList, key: HotkeyKey| -> usize {
        (0..list.row_count())
            .find(|&i| list.row(i).key == key)
            .unwrap()
    };

    list.filter_source(HotkeySourceFilter::Yours);
    assert!(list.shown().contains(&row_of(&list, moved)));
    assert!(!list.shown().contains(&row_of(&list, kept)));

    list.filter_source(HotkeySourceFilter::BuiltIn);
    assert!(list.shown().contains(&row_of(&list, kept)));
    assert!(!list.shown().contains(&row_of(&list, moved)));

    list.filter_source(HotkeySourceFilter::Plugins);
    assert_eq!(
        list.shown()
            .into_iter()
            .map(|i| list.row(i).name.as_str())
            .collect::<Vec<_>>(),
        vec!["plugin.com.example.hello.greet"]
    );

    list.filter_source(HotkeySourceFilter::Macros);
    assert_eq!(
        list.shown()
            .into_iter()
            .map(|i| list.row(i).name.as_str())
            .collect::<Vec<_>>(),
        vec!["Script macro.lua-0"]
    );

    list.filter_source(HotkeySourceFilter::All);
    list.filter_conflicts(true);
    let shown = list.shown();
    assert!(shown.contains(&row_of(&list, kept)));
    assert!(shown.contains(&row_of(&list, moved)));
    assert!(!list.clashes(row_of(&list, kept)).is_empty());
}

// parity: Hotkeys.SearchNarrowsTheFilter
#[test]
fn search_narrows_the_filter() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());

    list.search("ctrl-shift-h", None);
    assert!(
        list.shown()
            .into_iter()
            .any(|i| list.row(i).text == "Global History")
    );
    list.filter(HotkeyFilterMode::Video);
    assert!(
        !list
            .shown()
            .into_iter()
            .any(|i| list.row(i).text == "Global History")
    );
    list.filter(HotkeyFilterMode::All);
    list.search("no such function", None);
    assert!(list.shown().is_empty());

    let extra = |r: &hikari_hotkeys::HotkeyListRow| -> String {
        if r.text == "Global Save" {
            "My Script".to_owned()
        } else {
            String::new()
        }
    };
    list.search("my script", Some(Box::new(extra)));
    let shown = list.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(list.row(shown[0]).text, "Global Save");

    list.search("", None);
    assert_eq!(list.shown().len(), list.row_count());
}

// parity: Hotkeys.ResetAllIsOneStep
#[test]
fn reset_all_is_one_step() {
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
    list.remove(open, &live);
    list.filter(HotkeyFilterMode::Video);
    list.reset_all(&live);
    assert_eq!(list.row(history).accel, "Ctrl-Shift-H");
    assert_eq!(list.row(open).accel, "Ctrl-O");
    assert_eq!(
        list.copy_map()[&HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Shift-H"
    );
    assert_eq!(list.row(history).visible, 0);
    list.undo();
    assert_eq!(list.row(history).accel, "Ctrl-Shift-J");
    assert_eq!(list.row(open).accel, "");
    list.redo();
    assert_eq!(list.row(open).accel, "Ctrl-O");
}

// parity: Hotkeys.ResetAllRerunsTheSearch
#[test]
fn reset_all_reruns_the_search() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());
    let history = list.find("Global History").unwrap();
    list.map(
        history,
        "Ctrl-Shift-J",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
        &live,
    );
    list.search("ctrl-shift-j", None);
    assert!(list.shown().contains(&history));
    list.reset_all(&live);
    assert!(!list.shown().contains(&history));
    list.search("ctrl-shift-h", None);
    assert!(list.shown().contains(&history));
}

// parity: Hotkeys.EditsRerunTheSearch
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

// parity: Hotkeys.MapSetsTheBindingAndCommitWritesTheCopy
#[test]
fn map_sets_the_binding_and_commit_writes_the_copy() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());
    let history = list.find("Global History").unwrap();
    assert_eq!(list.map_name(history), "History");
    assert!(list.map_offers_windows(history));
    assert!(
        list.map_conflict(history, "Ctrl-Shift-J", HotkeyWindow::Global, &live)
            .is_none()
    );
    assert_eq!(list.copy_map(), &live);
    list.map(
        history,
        "Ctrl-Shift-J",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
        &live,
    );
    assert_eq!(list.row(history).accel, "Ctrl-Shift-J");
    assert!(list.row(history).key_modified);
    assert!(list.row(history).text_modified);
    assert!(list.modified());
    let committed = list.commit().expect("expected commit");
    assert_eq!(
        committed[&HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Shift-J"
    );
    assert!(!list.row(history).key_modified);
    assert!(!list.modified());
    assert!(list.commit().is_none());
}

// parity: Hotkeys.VideoControlDefaultsShareNoKeyWithAGlobalOrEditboxDefault
#[test]
fn video_control_defaults_share_no_key_with_global_or_editbox_default() {
    let defaults = default_hotkeys();
    for id in [5361, 5365, 5366, 5369, 5370] {
        let accel = default_hotkey(HotkeyKey {
            id,
            window: HotkeyWindow::Global,
        });
        assert!(!accel.is_empty(), "{id}");
        for (key, hotkey) in &defaults {
            if key.id != id && matches!(key.window, HotkeyWindow::Global | HotkeyWindow::Editor) {
                assert_ne!(hotkey.accel, accel, "{id} and {}", key.id);
            }
        }
    }
}

// parity: Hotkeys.ConflictsPerWindow
#[test]
fn conflicts_per_window() {
    let live = default_hotkeys();
    {
        let mut list = HotkeyList::new(HotkeyMap::new());
        list.build(&live, None, &HotkeyListOrder::default());
        let history = list.find("Global History").unwrap();
        let c = list
            .map_conflict(history, "Ctrl-S", HotkeyWindow::Global, &live)
            .unwrap();
        assert!(c.doubled);
        assert!(c.can_switch);
        list.map(
            history,
            "Ctrl-S",
            HotkeyWindow::Global,
            HotkeyAnswer::Switch,
            &live,
        );
        assert_eq!(list.row(history).accel, "Ctrl-S");
        assert_eq!(row_named(&list, "Global Save").accel, "Ctrl-Shift-H");
        let open = list.find("Global Open subtitles…").unwrap();
        list.map(
            open,
            "Ctrl-S",
            HotkeyWindow::Global,
            HotkeyAnswer::Delete,
            &live,
        );
        assert_eq!(list.row(history).accel, "");
        assert_eq!(list.row(open).accel, "Ctrl-S");
    }
    {
        let mut list = HotkeyList::new(HotkeyMap::new());
        list.build(&live, None, &HotkeyListOrder::default());
        let dup = list.find("Subtitles Duplicate lines").unwrap();
        let c = list
            .map_conflict(dup, "Ctrl-R", HotkeyWindow::Grid, &live)
            .unwrap();
        assert!(!c.doubled);
        assert!(c.can_switch);
        assert!(c.can_set_anyway);
        assert_eq!(c.commands, vec!["Next untranslated line"]);
        list.map(
            dup,
            "Ctrl-R",
            HotkeyWindow::Grid,
            HotkeyAnswer::SetAnyway,
            &live,
        );
        assert_eq!(list.row(dup).accel, "Ctrl-R");
        assert_eq!(
            row_named(&list, "Editor Next untranslated line").accel,
            "Ctrl-R"
        );
        let save = list.find("Global Save").unwrap();
        list.map(
            save,
            "Ctrl-R",
            HotkeyWindow::Video,
            HotkeyAnswer::SetAnyway,
            &live,
        );
        let history = list.find("Global History").unwrap();
        let c = list
            .map_conflict(history, "Ctrl-R", HotkeyWindow::Global, &live)
            .unwrap();
        assert_eq!(c.count, 3);
        assert!(!c.can_switch);
        assert_eq!(
            c.commands,
            vec!["Duplicate lines", "Next untranslated line", "Save"]
        );
        list.map(
            history,
            "Ctrl-R",
            HotkeyWindow::Global,
            HotkeyAnswer::Delete,
            &live,
        );
        assert_eq!(list.row(dup).accel, "");
        assert_eq!(row_named(&list, "Editor Next untranslated line").accel, "");
    }
    {
        let mut list = HotkeyList::new(HotkeyMap::new());
        list.build(&live, None, &HotkeyListOrder::default());
        let stop = list.find("Video Stop").unwrap();
        let c = list
            .map_conflict(stop, "E", HotkeyWindow::Video, &live)
            .unwrap();
        assert!(c.doubled);
        assert_eq!(c.commands, vec!["Play the first 500 ms"]);
        let new_tab = list.find("Global Open new tab").unwrap();
        assert!(
            list.map_conflict(new_tab, "Shift-L", HotkeyWindow::Global, &live)
                .is_none()
        );
    }
    {
        let mut with_script = live.clone();
        with_script.insert(
            HotkeyKey {
                id: FIRST_SCRIPT_HOTKEY_ID,
                window: HotkeyWindow::Global,
            },
            Hotkey {
                name: "Script a.lua-1".to_owned(),
                accel: "Ctrl-K".to_owned(),
            },
        );
        let mut list = HotkeyList::new(HotkeyMap::new());
        list.build(&with_script, None, &HotkeyListOrder::default());
        let history = list.find("Global History").unwrap();
        let c = list
            .map_conflict(history, "Ctrl-K", HotkeyWindow::Global, &with_script)
            .unwrap();
        assert_eq!(c.commands, vec!["Script a.lua-1"]);
        list.map(
            history,
            "Ctrl-K",
            HotkeyWindow::Global,
            HotkeyAnswer::Delete,
            &with_script,
        );
        assert_eq!(row_named(&list, "Global Script a.lua-1").accel, "Ctrl-K");
        assert_eq!(list.row(history).accel, "Ctrl-K");
    }
}

// parity: Hotkeys.MapToAnotherWindowAddsOrUpdatesItsRow
#[test]
fn map_to_another_window_adds_or_updates_its_row() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());
    let initial = list.row_count();
    let save = list.find("Global Save").unwrap();
    list.map(save, "F7", HotkeyWindow::Video, HotkeyAnswer::Cancel, &live);
    assert_eq!(list.row(save).accel, "Ctrl-S");
    assert_eq!(list.row_count(), initial + 1);
    let added = list.row(initial);
    assert_eq!(added.text, "Video Save");
    assert_eq!(
        added.key,
        HotkeyKey {
            id: SAVE_ID,
            window: HotkeyWindow::Video,
        }
    );
    assert_eq!(added.accel, "F7");
    assert_eq!(list.selection(), None);
    assert_eq!(
        list.copy_map()[&HotkeyKey {
            id: SAVE_ID,
            window: HotkeyWindow::Video,
        }]
            .accel,
        "F7"
    );
    list.map(save, "F6", HotkeyWindow::Video, HotkeyAnswer::Cancel, &live);
    assert_eq!(list.row_count(), initial + 1);
    assert_eq!(list.row(initial).accel, "F6");
    assert_eq!(list.selection(), Some(initial));
}

// parity: Hotkeys.ResetDeleteUndoRedo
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
    let committed = list.commit().expect("expected commit");
    assert_eq!(
        committed[&HotkeyKey {
            id: SAVE_ID,
            window: HotkeyWindow::Video,
        }]
            .accel,
        "F7"
    );
}

// parity: Hotkeys.TheCopyOutlivesTheDialogAndSetDefault
#[test]
fn the_copy_outlives_the_dialog_and_set_default() {
    let mut live = default_hotkeys();
    let copy = {
        let mut first = HotkeyList::new(HotkeyMap::new());
        first.build(&live, None, &HotkeyListOrder::default());
        let history = first.find("Global History").unwrap();
        first.map(
            history,
            "Ctrl-Shift-J",
            HotkeyWindow::Global,
            HotkeyAnswer::Cancel,
            &live,
        );
        first.into_copy_map()
    };
    map_hotkey_now(
        &mut live,
        DUPLICATE_ID,
        "Duplicate lines",
        "Ctrl-Shift-D",
        HotkeyWindow::Grid,
        HotkeyAnswer::Cancel,
    );
    let mut second = HotkeyList::new(copy);
    second.build(&live, None, &HotkeyListOrder::default());
    assert_eq!(row_named(&second, "Global History").accel, "Ctrl-Shift-H");
    assert_eq!(
        row_named(&second, "Subtitles Duplicate lines").accel,
        "Ctrl-Shift-D"
    );
    let save = second.find("Global Save").unwrap();
    second.remove(save, &live);
    let committed = second.commit().expect("expected commit");
    assert_eq!(
        committed[&HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Shift-J"
    );
    assert_eq!(
        committed[&HotkeyKey {
            id: DUPLICATE_ID,
            window: HotkeyWindow::Grid,
        }]
            .accel,
        "Ctrl-D"
    );
    assert_eq!(
        committed[&HotkeyKey {
            id: SAVE_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        ""
    );

    let copy = second.into_copy_map();
    let mut third = HotkeyList::new(copy);
    third.build(&committed, None, &HotkeyListOrder::default());
    let open = third.find("Global Open subtitles…").unwrap();
    third.map(
        open,
        "F7",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
        &committed,
    );
    third.filter(HotkeyFilterMode::Global);
    let reset = default_hotkeys();
    let total = third.row_count();
    third.clear();
    third.build(&reset, None, &HotkeyListOrder::default());
    assert_eq!(third.shown().len(), total);
    assert_eq!(third.filter_mode(), HotkeyFilterMode::Global);
    assert_eq!(row_named(&third, "Global Open subtitles…").accel, "Ctrl-O");
    assert!(third.modified());
    third.undo();
    assert_eq!(row_named(&third, "Global Open subtitles…").accel, "Ctrl-O");
    let find_row = third.find("Global Find…").unwrap();
    third.remove(find_row, &reset);
    third.undo();
    assert_eq!(row_named(&third, "Global Find…").accel, "Ctrl-F");
    let after = third.commit().expect("expected commit");
    assert_eq!(
        after[&HotkeyKey {
            id: OPEN_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "F7"
    );
    assert_eq!(
        after[&HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Shift-J"
    );
}

// parity: Hotkeys.GestureMapsAtOnce
#[test]
fn gesture_maps_at_once() {
    let mut live = default_hotkeys();
    let c = map_hotkey_now_conflict(&live, SAVE_ID, "Ctrl-S", HotkeyWindow::Global).unwrap();
    assert!(c.doubled);
    assert_eq!(c.commands, vec!["Save"]);

    let video_stop = id_of("VIDEO_STOP");
    let c = map_hotkey_now_conflict(&live, video_stop, "E", HotkeyWindow::Video).unwrap();
    assert!(!c.doubled);
    assert_eq!(c.commands, vec!["Play the first 500 ms"]);

    let r = map_hotkey_now(
        &mut live,
        video_stop,
        "Stop",
        "E",
        HotkeyWindow::Video,
        HotkeyAnswer::SetAnyway,
    );
    assert!(r.changed);
    assert!(r.save_audio);
    assert_eq!(
        live[&HotkeyKey {
            id: video_stop,
            window: HotkeyWindow::Video,
        }]
            .accel,
        "E"
    );
    assert_eq!(
        live[&HotkeyKey {
            id: id_of("AUDIO_PLAY_500MS_FIRST"),
            window: HotkeyWindow::Audio,
        }]
            .accel,
        "E"
    );

    let before = live.clone();
    let r = map_hotkey_now(
        &mut live,
        HISTORY_ID,
        "History",
        "Ctrl-S",
        HotkeyWindow::Global,
        HotkeyAnswer::Cancel,
    );
    assert!(!r.changed);
    assert_eq!(live, before);

    let r = map_hotkey_now(
        &mut live,
        id_of("AUDIO_GOTO"),
        "Go to selection",
        "F12",
        HotkeyWindow::Audio,
        HotkeyAnswer::Cancel,
    );
    assert!(r.changed);
    assert!(r.save_audio);
}

// parity: Hotkeys.GestureSwitchFollowsLegacyOrder
#[test]
fn gesture_switch_follows_legacy_order() {
    let mut live = HotkeyMap::new();
    live.insert(
        HotkeyKey {
            id: 5005,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: String::new(),
            accel: "Ctrl-K".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: String::new(),
            accel: "Ctrl-K".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: OPEN_ID,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: String::new(),
            accel: "Ctrl-K".to_owned(),
        },
    );
    live.insert(
        HotkeyKey {
            id: DUPLICATE_ID,
            window: HotkeyWindow::Grid,
        },
        Hotkey {
            name: String::new(),
            accel: "Ctrl-K".to_owned(),
        },
    );

    let c = map_hotkey_now_conflict(&live, HISTORY_ID, "Ctrl-K", HotkeyWindow::Global).unwrap();
    assert!(c.doubled);
    let r = map_hotkey_now(
        &mut live,
        HISTORY_ID,
        "History",
        "Ctrl-K",
        HotkeyWindow::Global,
        HotkeyAnswer::Switch,
    );
    assert!(r.changed);
    assert_eq!(
        live[&HotkeyKey {
            id: 5005,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-K"
    );
    assert_eq!(
        live[&HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-K"
    );
    assert_eq!(
        live[&HotkeyKey {
            id: OPEN_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        ""
    );
    assert_eq!(
        live[&HotkeyKey {
            id: DUPLICATE_ID,
            window: HotkeyWindow::Grid,
        }]
            .accel,
        "Ctrl-K"
    );

    live.get_mut(&HotkeyKey {
        id: OPEN_ID,
        window: HotkeyWindow::Global,
    })
    .unwrap()
    .accel = "Ctrl-J".to_owned();
    live.get_mut(&HotkeyKey {
        id: 5005,
        window: HotkeyWindow::Global,
    })
    .unwrap()
    .accel = "Ctrl-J".to_owned();
    map_hotkey_now(
        &mut live,
        HISTORY_ID,
        "History",
        "Ctrl-J",
        HotkeyWindow::Global,
        HotkeyAnswer::Switch,
    );
    assert_eq!(
        live[&HotkeyKey {
            id: 5005,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-K"
    );
    assert_eq!(
        live[&HotkeyKey {
            id: OPEN_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-K"
    );
    assert_eq!(
        live[&HotkeyKey {
            id: HISTORY_ID,
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-J"
    );
}

// parity: Hotkeys.InvalidKeysAreReportedAsGetHKeyLogsThem
#[test]
fn invalid_keys_are_reported_as_get_hkey_logs_them() {
    assert_eq!(invalid_hotkey_key("Ctrl-Bogus").as_deref(), Some("Bogus"));
    assert_eq!(invalid_hotkey_key("Ctrl-Shift").as_deref(), Some("Shift"));
    assert_eq!(invalid_hotkey_key("Num 0"), None);
    assert_eq!(invalid_hotkey_key("Num -"), None);
    assert_eq!(invalid_hotkey_key("Ctrl-A"), None);
    assert_eq!(invalid_hotkey_key("Alt-é"), None);
    assert_eq!(qt_keys_of_accel("Alt-é"), "");
    assert_eq!(invalid_hotkey_key("Alt-😀").as_deref(), Some("😀"));
    assert_eq!(invalid_hotkey_key(""), None);
}

// parity: Hotkeys.NumericLabelsAreReadWithEachPlatformsWxAtoi
#[test]
fn numeric_labels_are_read_with_each_platforms_wx_atoi() {
    assert_eq!(hotkey_label_number("99999999999", true), i32::MAX);
    assert_eq!(hotkey_label_number("99999999999", false), 1_215_752_191);
    assert_eq!(hotkey_label_number("-99999999999", true), i32::MIN);
    assert_eq!(hotkey_label_number("-99999999999", false), -1_215_752_191);
    assert_eq!(hotkey_label_number("4294971297", true), i32::MAX);
    assert_eq!(hotkey_label_number("4294971297", false), 4001);
    assert_eq!(
        hotkey_label_number("99999999999999999999999", true),
        i32::MAX
    );
    assert_eq!(hotkey_label_number("99999999999999999999999", false), -1);
    for windows in [true, false] {
        assert_eq!(hotkey_label_number("+4527", windows), DUPLICATE_ID);
        assert_eq!(hotkey_label_number("-5", windows), -5);
        assert_eq!(hotkey_label_number("-", windows), 0);
        assert_eq!(hotkey_label_number("2147483647", windows), i32::MAX);
    }

    for windows in [true, false] {
        let mut map = HotkeyMap::new();
        read_hotkey_lines_for_platform(
            &mut map,
            &[
                "99999999999 G=Ctrl-K",
                "4294971297 S=F1",
                "-5 S=F2",
                "+4527 S=F3",
                "12a G=F4",
            ],
            windows,
        );
        let overflow_id = if windows { i32::MAX } else { 1_215_752_191 };
        assert_eq!(
            map[&HotkeyKey {
                id: overflow_id,
                window: HotkeyWindow::Global,
            }]
                .accel,
            "Ctrl-K"
        );
        assert_eq!(
            map.contains_key(&HotkeyKey {
                id: 4001,
                window: HotkeyWindow::Grid,
            }),
            !windows
        );
        assert_eq!(
            map[&HotkeyKey {
                id: -5,
                window: HotkeyWindow::Grid,
            }]
                .accel,
            "F2"
        );
        assert_eq!(
            map[&HotkeyKey {
                id: DUPLICATE_ID,
                window: HotkeyWindow::Grid,
            }]
                .accel,
            "F3"
        );
        assert_eq!(
            map[&HotkeyKey {
                id: 0,
                window: HotkeyWindow::Global,
            }]
                .accel,
            "F4"
        );
        let mut expected = vec!["GRID_DUPLICATE_LINES S=F3".to_owned()];
        if !windows {
            expected.insert(0, "GRID_HIDE_LAYER S=F1".to_owned());
        }
        assert_eq!(hotkey_lines(&map, false), expected);
    }

    let mut host = HotkeyMap::new();
    read_hotkey_lines(&mut host, &["99999999999 G=Ctrl-K"]);
    let expected_host_id = if cfg!(windows) {
        i32::MAX
    } else {
        1_215_752_191
    };
    assert!(host.contains_key(&HotkeyKey {
        id: expected_host_id,
        window: HotkeyWindow::Global,
    }));
}

// parity: Hotkeys.FilteredListShowsAndHidesBlocks
#[test]
fn filtered_list_shows_and_hides_blocks() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let mut defaults = default_hotkeys();
    defaults.remove(&HotkeyKey {
        id: 5369,
        window: HotkeyWindow::Global,
    });
    defaults.remove(&HotkeyKey {
        id: 5370,
        window: HotkeyWindow::Global,
    });
    let order = HotkeyListOrder {
        menu: vec![5369, 5370],
        name_less: None,
    };
    list.build(&defaults, None, &order);
    assert!(!list.is_filtered());

    list.filter(HotkeyFilterMode::SetShortcuts);
    assert!(list.is_filtered());
    let shown = list.shown();
    assert_eq!(shown[0], 2);
    assert_eq!(list.hidden_block(-1), HiddenBlockState::Hidden);

    list.toggle_block(-1);
    assert_eq!(list.hidden_block(-1), HiddenBlockState::Shown);
    assert!(list.shown().contains(&0));
    assert!(list.shown().contains(&1));

    list.toggle_block(-1);
    assert_eq!(list.hidden_block(-1), HiddenBlockState::Hidden);
    assert!(!list.shown().contains(&0));
}

// parity: Hotkeys.RetiredIndexingBindingsAreDropped
#[test]
fn retired_indexing_bindings_are_dropped() {
    let mut map = HotkeyMap::new();
    read_hotkey_lines(
        &mut map,
        &[
            "GLOBAL_VIDEO_INDEXING G=Ctrl-Shift-F",
            "GLOBAL_SAVE_SUBS G=Ctrl-S",
            "VIDEO_DELETE_FILE V=Delete",
        ],
    );
    let indexing = id_of("GLOBAL_VIDEO_INDEXING");
    let unload = id_of("VIDEO_DELETE_FILE");
    assert!(map.contains_key(&HotkeyKey {
        id: indexing,
        window: HotkeyWindow::Global,
    }));
    assert!(is_retired_hotkey(indexing));
    assert!(!is_retired_hotkey(unload));
    let dropped = drop_retired_hotkeys(&mut map);
    assert_eq!(dropped.len(), 1);
    assert_eq!(
        dropped[0].0,
        HotkeyKey {
            id: indexing,
            window: HotkeyWindow::Global,
        }
    );
    assert_eq!(dropped[0].1.accel, "Ctrl-Shift-F");
    assert!(!map.contains_key(&HotkeyKey {
        id: indexing,
        window: HotkeyWindow::Global,
    }));
    assert_eq!(map.len(), 2);
    assert_eq!(hotkey_name(unload), Some("Unload video"));
    assert_eq!(hotkey_name(indexing), None);
    assert!(drop_retired_hotkeys(&mut map).is_empty());
    for line in hotkey_lines(&map, false) {
        assert!(!line.contains("GLOBAL_VIDEO_INDEXING"));
    }
}

// parity: Hotkeys.RetiredFixMinorErrorsBindingsAreDroppedAndTheIdStaysTaken
#[test]
fn retired_fix_minor_errors_bindings_are_dropped_and_the_id_stays_taken() {
    let mut map = HotkeyMap::new();
    read_hotkey_lines(
        &mut map,
        &[
            "GLOBAL_MISSPELLS_REPLACER G=Ctrl-Shift-M",
            "GLOBAL_SAVE_SUBS G=Ctrl-S",
        ],
    );
    let removed = id_of("GLOBAL_MISSPELLS_REPLACER");
    assert_eq!(removed, 5012);
    assert!(is_retired_hotkey(removed));
    let dropped = drop_retired_hotkeys(&mut map);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].1.accel, "Ctrl-Shift-M");
    assert_eq!(map.len(), 1);
    assert_eq!(hotkey_name(removed), None);
    for action in hotkey_actions() {
        assert!(action.id != removed || action.symbol == "GLOBAL_MISSPELLS_REPLACER");
    }
}

// parity: Hotkeys.RetiredAutomationHotkeysWindowBindingsAreDropped
#[test]
fn retired_automation_hotkeys_window_bindings_are_dropped() {
    let mut map = HotkeyMap::new();
    read_hotkey_lines(
        &mut map,
        &[
            "GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW G=Ctrl-Shift-H",
            "GLOBAL_SAVE_SUBS G=Ctrl-S",
        ],
    );
    let window = id_of("GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW");
    assert!(map.contains_key(&HotkeyKey {
        id: window,
        window: HotkeyWindow::Global,
    }));
    assert!(is_retired_hotkey(window));
    assert!(!is_retired_hotkey(id_of("GLOBAL_AUTOMATION_LOAD_SCRIPT")));
    let dropped = drop_retired_hotkeys(&mut map);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].1.accel, "Ctrl-Shift-H");
    assert_eq!(map.len(), 1);
    assert_eq!(hotkey_name(window), None);
    let mut list = HotkeyList::new(HotkeyMap::new());
    list.build(&default_hotkeys(), None, &HotkeyListOrder::default());
    assert_eq!(list.find("Global Open shortcut mapping window"), None);
}

// parity: Hotkeys.RetiredViewAndEditorBindingsAreDropped
#[test]
fn retired_view_and_editor_bindings_are_dropped() {
    let mut map = HotkeyMap::new();
    read_hotkey_lines(
        &mut map,
        &[
            "GLOBAL_VIEW_ALL G=Ctrl-1",
            "GLOBAL_VIEW_VIDEO G=Ctrl-2",
            "GLOBAL_VIEW_AUDIO G=Ctrl-3",
            "5034 G=Ctrl-4",
            "GLOBAL_VIEW_SUBS G=Ctrl-5",
            "GLOBAL_EDITOR G=Ctrl-E",
            "GLOBAL_SAVE_SUBS G=Ctrl-S",
        ],
    );
    let mut retired = Vec::new();
    for symbol in [
        "GLOBAL_VIEW_ALL",
        "GLOBAL_VIEW_AUDIO",
        "GLOBAL_VIEW_VIDEO",
        "GLOBAL_VIEW_ONLY_VIDEO",
        "GLOBAL_VIEW_SUBS",
        "GLOBAL_EDITOR",
    ] {
        let id = id_of(symbol);
        assert!(is_retired_hotkey(id), "{symbol}");
        assert_eq!(hotkey_name(id), None, "{symbol}");
        assert_eq!(
            default_hotkey(HotkeyKey {
                id,
                window: HotkeyWindow::Global,
            }),
            ""
        );
        retired.push(id);
    }
    assert_eq!(id_of("GLOBAL_VIEW_ONLY_VIDEO"), 5034);
    assert!(!is_retired_hotkey(SAVE_ID));
    assert!(!is_retired_hotkey(5030));
    assert!(!is_retired_hotkey(5036));
    assert!(!is_retired_hotkey(5108));
    assert!(!is_retired_hotkey(5110));
    let dropped = drop_retired_hotkeys(&mut map);
    assert_eq!(dropped.len(), 6);
    for (key, _) in &dropped {
        assert!(retired.contains(&key.id));
    }
    assert!(map.contains_key(&HotkeyKey {
        id: SAVE_ID,
        window: HotkeyWindow::Global,
    }));
    for id in &retired {
        assert!(!map.contains_key(&HotkeyKey {
            id: *id,
            window: HotkeyWindow::Global,
        }));
    }
    for line in hotkey_lines(&map, false) {
        assert!(!line.contains("GLOBAL_VIEW_"));
        assert!(!line.starts_with("GLOBAL_EDITOR "));
    }
}

// parity: Hotkeys.RetiredConversionBindingsAreDropped
#[test]
fn retired_conversion_bindings_are_dropped() {
    let mut map = HotkeyMap::new();
    read_hotkey_lines(
        &mut map,
        &[
            "GLOBAL_CONVERT_TO_ASS G=F9",
            "GLOBAL_CONVERT_TO_SRT G=F8",
            "5022 G=Ctrl-F12",
            "GLOBAL_CONVERT_TO_MDVD G=Ctrl-Alt-M",
            "GLOBAL_CONVERT_TO_MPL2 G=F11",
            "GLOBAL_SAVE_SUBS G=Ctrl-S",
        ],
    );
    let mut retired = Vec::new();
    for symbol in [
        "GLOBAL_CONVERT_TO_ASS",
        "GLOBAL_CONVERT_TO_SRT",
        "GLOBAL_CONVERT_TO_TMP",
        "GLOBAL_CONVERT_TO_MDVD",
        "GLOBAL_CONVERT_TO_MPL2",
    ] {
        let id = id_of(symbol);
        assert!(is_retired_hotkey(id), "{symbol}");
        assert_eq!(hotkey_name(id), None, "{symbol}");
        assert_eq!(
            default_hotkey(HotkeyKey {
                id,
                window: HotkeyWindow::Global,
            }),
            ""
        );
        retired.push(id);
    }
    assert_eq!(id_of("GLOBAL_CONVERT_TO_TMP"), 5022);
    assert!(!is_retired_hotkey(5019));
    assert!(!is_retired_hotkey(5025));
    assert!(!is_retired_hotkey(id_of("GLOBAL_EXPORT_SUBS_AS")));
    let dropped = drop_retired_hotkeys(&mut map);
    assert_eq!(dropped.len(), 5);
    assert_eq!(map.len(), 1);
    for line in hotkey_lines(&map, false) {
        assert!(!line.contains("GLOBAL_CONVERT_TO_"));
    }
    let mut defaults = HotkeyMap::new();
    load_default_hotkeys(&mut defaults, false);
    for id in retired {
        assert!(!defaults.contains_key(&HotkeyKey {
            id,
            window: HotkeyWindow::Global,
        }));
    }
}

// parity: Hotkeys.RetiredBlankAudioBindingsAreDropped
#[test]
fn retired_blank_audio_bindings_are_dropped() {
    let mut map = HotkeyMap::new();
    read_hotkey_lines(
        &mut map,
        &[
            "GLOBAL_OPEN_DUMMY_AUDIO G=Ctrl-Alt-B",
            "GLOBAL_SAVE_SUBS G=Ctrl-S",
        ],
    );
    let blank = id_of("GLOBAL_OPEN_DUMMY_AUDIO");
    assert!(map.contains_key(&HotkeyKey {
        id: blank,
        window: HotkeyWindow::Global,
    }));
    assert!(is_retired_hotkey(blank));
    assert!(!is_retired_hotkey(id_of("GLOBAL_OPEN_DUMMY_VIDEO")));
    let dropped = drop_retired_hotkeys(&mut map);
    assert_eq!(dropped.len(), 1);
    assert_eq!(
        dropped[0].0,
        HotkeyKey {
            id: blank,
            window: HotkeyWindow::Global,
        }
    );
    assert_eq!(dropped[0].1.accel, "Ctrl-Alt-B");
    assert_eq!(map.len(), 1);
    assert_eq!(hotkey_name(blank), None);
    for line in hotkey_lines(&map, false) {
        assert!(!line.contains("GLOBAL_OPEN_DUMMY_AUDIO"));
    }
    let mut defaults = HotkeyMap::new();
    load_default_hotkeys(&mut defaults, false);
    assert!(!defaults.contains_key(&HotkeyKey {
        id: blank,
        window: HotkeyWindow::Global,
    }));
}

// parity: Hotkeys.TheNodeGraphHasItsOwnWindowAndKeys
#[test]
fn the_node_graph_has_its_own_window_and_keys() {
    assert_eq!(hotkey_window_of(6001), HotkeyWindow::NodeGraph);
    assert_eq!(hotkey_window_of(6999), HotkeyWindow::NodeGraph);
    assert_eq!(hotkey_window_of(7000), HotkeyWindow::Global);
    assert_eq!(hotkey_window_name(HotkeyWindow::NodeGraph), "Node graph");
    assert_eq!(hotkey_id_of("NODE_GRAPH_GROUP"), Some(6011));
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 6011,
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-G"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 6020,
            window: HotkeyWindow::NodeGraph,
        }),
        "Left"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 6018,
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-="
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 6019,
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl--"
    );
    assert_eq!(qt_keys_of_accel("Ctrl--"), "Ctrl+-");
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_RENAME"),
            window: HotkeyWindow::NodeGraph,
        }),
        "F2"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_ABOUT"),
            window: HotkeyWindow::NodeGraph,
        }),
        "F1"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_COMPARE_SOURCE"),
            window: HotkeyWindow::NodeGraph,
        }),
        "\\"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("VIDEO_COMPARE_SOURCE"),
            window: HotkeyWindow::Video,
        }),
        "\\"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_COPY"),
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-C"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_CUT"),
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-X"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_PASTE"),
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-V"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_DUPLICATE"),
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-D"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_BYPASS"),
            window: HotkeyWindow::NodeGraph,
        }),
        "B"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_COLLAPSE"),
            window: HotkeyWindow::NodeGraph,
        }),
        "H"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: id_of("NODE_GRAPH_FRAME"),
            window: HotkeyWindow::NodeGraph,
        }),
        "Ctrl-J"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 5244,
            window: HotkeyWindow::Global,
        }),
        "Ctrl-Shift-E"
    );
    assert_eq!(
        default_hotkey(HotkeyKey {
            id: 5338,
            window: HotkeyWindow::Global,
        }),
        "Ctrl-Shift-G"
    );
}

// parity: Hotkeys.NodeGraphKeysAreSavedWithTheirLetterAndReadBack
#[test]
fn node_graph_keys_are_saved_with_their_letter_and_read_back() {
    let mut map = HotkeyMap::new();
    map.insert(
        HotkeyKey {
            id: 6011,
            window: HotkeyWindow::NodeGraph,
        },
        Hotkey {
            name: "Group".to_owned(),
            accel: "Ctrl-Shift-J".to_owned(),
        },
    );
    let main = hotkey_lines(&map, false);
    assert_eq!(main, vec!["NODE_GRAPH_GROUP N=Ctrl-Shift-J"]);
    assert!(hotkey_lines(&map, true).is_empty());
    let mut read = HotkeyMap::new();
    read_hotkey_lines(&mut read, &main);
    assert_eq!(read.len(), 1);
    let (key, value) = read.iter().next().unwrap();
    assert_eq!(
        *key,
        HotkeyKey {
            id: 6011,
            window: HotkeyWindow::NodeGraph,
        }
    );
    assert_eq!(value.accel, "Ctrl-Shift-J");
}

// parity: Hotkeys.NodeGraphRowsFollowTheAudioRowsAndHaveTheirOwnFilter
#[test]
fn node_graph_rows_follow_the_audio_rows_and_have_their_own_filter() {
    let mut list = HotkeyList::new(HotkeyMap::new());
    let live = default_hotkeys();
    list.build(&live, None, &HotkeyListOrder::default());
    let mut windows = Vec::new();
    for i in 0..list.row_count() {
        let w = list.row(i).key.window;
        if windows.last() != Some(&w) {
            windows.push(w);
        }
    }
    assert_eq!(windows.len(), HOTKEY_WINDOWS);
    assert_eq!(windows, HotkeyWindow::ALL);

    list.filter(HotkeyFilterMode::NodeGraph);
    let shown = list.shown();
    assert_eq!(shown.len(), 29);
    assert_eq!(list.row(shown[0]).text, "Node graph Add node…");
    assert_eq!(
        list.row(*shown.last().unwrap()).text,
        "Node graph Compare with the source"
    );
    for i in shown {
        assert_eq!(list.row(i).key.window, HotkeyWindow::NodeGraph);
    }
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
    });
    reg.load_saved(&[
        SavedScriptBinding {
            id: "Script clean.lua-0".to_owned(),
            window: HotkeyWindow::Grid,
            shortcut: "Ctrl+Alt+C".to_owned(),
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
        reg.taken_defaults()
            .contains_key("plugin.hello.clashes_save")
    );
    assert!(reg.taken_defaults()["plugin.hello.clashes_save"].contains("Save"));
    assert_eq!(
        reg.active_shortcut("Script clean.lua-0"),
        Some((HotkeyWindow::Grid, "Alt-Ctrl-C"))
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
