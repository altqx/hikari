use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use hikari_hotkeys::{
    AUDIO_COMMIT_ID, GLOBAL_CLOSE_WINDOW_ID, GLOBAL_QUIT_ID, HotkeyKey, HotkeyMap, HotkeyWindow,
    hotkey_actions, hotkey_id_of, hotkey_lines, hotkey_name, hotkey_window_name, hotkey_window_of,
    is_retired_hotkey, load_default_hotkeys, read_hotkey_file, read_hotkey_lines,
};
use hikari_settings::migrations::{
    AUDIO_HOTKEYS_SETTING, AUTOMATION_HOTKEYS_SETTING, HOTKEYS_SETTING,
};
use hikari_settings::{
    DefaultValue, Defaults, MemoryStorage, SETTING_DEFINITIONS, SettingDefinition,
    SettingDisposition, SettingType, SettingValue, Settings, find_legacy_setting,
};
use hikari_settings_import::{
    Destination, DestinationFile, Disposition, Interpretation, MAPPING_VERSION,
    MAX_SOURCE_FILE_BYTES, Plan, PlanOptions, PlanRow, Profile, ReadBy, RowKind, SourceFile,
    SourceKind, TableMode, accel_of_aegisub_keys, aegisub_commands, apply_plan, build_plan,
    config_needs_conversion, decode_settings_text, is_foreign_path, is_retired_option,
    known_sources, legacy_table, profile_of, proposed_rows, read_aegisub_hotkey_file,
    read_config_file, receipt_of, sha256_hex,
};

const HEADER: &str = "[HikariSub v0.0.1-rc.1]\r\n";
const BUILD_HEADER: &str = "[Kainote v0.9.0.1500]\r\n";
const AEGISUB_FLAVOURS: &[&str] = &["3.1.3", "3.2.2", "arch1t3cht-3.4.2", "3.5"];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn read_fixture(rel: &str) -> String {
    let path = repo_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn csv_fields(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quoted {
            if b == b'"' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                field.push('"');
                i += 2;
                continue;
            }
            if b == b'"' {
                quoted = false;
            } else {
                field.push(b as char);
            }
        } else if b == b'"' {
            quoted = true;
        } else if b == b',' {
            out.push(std::mem::take(&mut field));
        } else if b != b'\r' {
            field.push(b as char);
        }
        i += 1;
    }
    out.push(field);
    out
}

fn csv_rows(rel: &str) -> Vec<Vec<String>> {
    let content = read_fixture(rel);
    content
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(csv_fields)
        .collect()
}

fn source(kind: SourceKind, path: &str, bytes: impl Into<Vec<u8>>) -> SourceFile {
    let bytes = bytes.into();
    let sha256 = sha256_hex(&bytes);
    SourceFile {
        kind,
        path: path.to_owned(),
        bytes,
        sha256,
    }
}

fn config_with(body: &str, header: &str) -> SourceFile {
    source(
        SourceKind::Config,
        "Config/Config.txt",
        format!("{header}{body}").into_bytes(),
    )
}

fn config(body: &str) -> SourceFile {
    config_with(body, HEADER)
}

fn audio_config_with(body: &str, header: &str) -> SourceFile {
    source(
        SourceKind::AudioConfig,
        "Config/AudioConfig.txt",
        format!("{header}{body}").into_bytes(),
    )
}

fn audio_config(body: &str) -> SourceFile {
    audio_config_with(body, HEADER)
}

fn hotkeys_with(body: &str, header: &str) -> SourceFile {
    source(
        SourceKind::Hotkeys,
        "Config/Hotkeys.txt",
        format!("{header}{body}").into_bytes(),
    )
}

fn hotkeys(body: &str) -> SourceFile {
    hotkeys_with(body, BUILD_HEADER)
}

fn audio_hotkeys(body: &str) -> SourceFile {
    source(
        SourceKind::AudioHotkeys,
        "Config/AudioHotkeys.txt",
        format!("{BUILD_HEADER}{body}").into_bytes(),
    )
}

fn aegisub(json: &str) -> SourceFile {
    source(SourceKind::AegisubHotkeys, "hotkey.json", json.as_bytes())
}

fn aegisub_fixture(name: &str) -> String {
    read_fixture(&format!("tests/fixtures/aegisub-hotkeys/{name}.json"))
}

fn padding() -> String {
    let mut out = String::new();
    for i in 1..=11 {
        out.push_str(&format!("EDITBOX_TAG_BUTTON_VALUE{i}=\r\n"));
    }
    out
}

fn linux_host() -> Destination {
    Destination::default()
}

fn read_by(read_by: ReadBy) -> PlanOptions<'static> {
    PlanOptions {
        read_by,
        ..PlanOptions::default()
    }
}

fn row_of<'a>(plan: &'a Plan, id: &str) -> &'a PlanRow {
    plan.row(id)
        .unwrap_or_else(|| panic!("expected plan row {id}"))
}

fn rows_keyed<'a>(plan: &'a Plan, key: &str) -> Vec<&'a PlanRow> {
    plan.rows
        .iter()
        .filter(|row| row.source_key == key)
        .collect()
}

fn sample_raw(def: &SettingDefinition) -> String {
    if def.legacy_key == "AUDIO_SPECTRUM_NON_LINEAR_ON" || def.legacy_key == "GRID_HIDE_TAGS" {
        return "true".to_owned();
    }
    match def.setting_type {
        SettingType::Bool => {
            if matches!(def.default, DefaultValue::Bool(true)) {
                "false".to_owned()
            } else {
                "true".to_owned()
            }
        }
        SettingType::Int => match def.default {
            DefaultValue::Int(v) => (v + 7).to_string(),
            _ => unreachable!(),
        },
        SettingType::String => match def.default {
            DefaultValue::Text(s) => format!("{s}x"),
            _ => unreachable!(),
        },
        SettingType::StringList => "{\n\ta\n\t\n\tb\n}".to_owned(),
    }
}

fn destination_of(profile: &Profile, mut base: Destination) -> Destination {
    base.values = profile.values.clone();
    base.files.clear();
    for (path, bytes) in &profile.files {
        base.files.insert(
            path.clone(),
            DestinationFile {
                sha256: sha256_hex(bytes),
                bytes: bytes.clone(),
            },
        );
    }
    base
}

fn string_list(val: &SettingValue) -> &[String] {
    match val {
        SettingValue::List(items) => items,
        other => panic!("expected SettingValue::List, got {other:?}"),
    }
}

// parity: SettingsImport.KnownSourcesAreLegacysFiles
#[test]
fn known_sources_are_legacys_files() {
    let paths: Vec<&str> = known_sources().iter().map(|s| s.path).collect();
    assert_eq!(
        paths,
        vec![
            "Config/Config.txt",
            "Config/AudioConfig.txt",
            "Config/Hotkeys.txt",
            "Config/AudioHotkeys.txt",
            "Config/Rules.txt",
            "Dictionary/UserDic.udic",
            "hotkey.json",
        ]
    );
}

// parity: SettingsImport.AegisubKeysBecomeHikariSubAccelerators
#[test]
fn aegisub_keys_become_hikari_sub_accelerators() {
    assert_eq!(accel_of_aegisub_keys("Ctrl-Shift-S"), "Ctrl-Shift-S");
    assert_eq!(accel_of_aegisub_keys("Ctrl-Alt-Up"), "Alt-Ctrl-Up");
    assert_eq!(accel_of_aegisub_keys("KP_5"), "Num 5");
    assert_eq!(accel_of_aegisub_keys("Shift-KP_Add"), "Shift-Num +");
    assert_eq!(accel_of_aegisub_keys("KP_Enter"), "Num Enter");
    assert_eq!(accel_of_aegisub_keys("PageDown"), "PgDn");
    assert_eq!(accel_of_aegisub_keys("Ctrl-Hyphen"), "Ctrl--");
    assert_eq!(accel_of_aegisub_keys("Ctrl--"), "Ctrl--");
    assert_eq!(accel_of_aegisub_keys("Return"), "Enter");
    assert_eq!(accel_of_aegisub_keys("F12"), "F12");
    for none in ["Escape", "F13", "KP_Home", "Num_Lock", "Print", "Ctrl-", ""] {
        assert_eq!(accel_of_aegisub_keys(none), "", "{none}");
    }
}

// parity: SettingsImport.EveryAegisubCommandHasASymbolOrAReason
#[test]
fn every_aegisub_command_has_a_symbol_or_a_reason() {
    let mut seen = BTreeSet::new();
    for cmd in aegisub_commands() {
        assert!(seen.insert(cmd.command), "duplicate {}", cmd.command);
        if cmd.symbol.is_empty() {
            assert!(!cmd.reason.is_empty(), "empty reason for {}", cmd.command);
        } else {
            let id = hotkey_id_of(cmd.symbol).unwrap_or(-1);
            assert!(
                id >= 100,
                "unknown symbol {} for {}",
                cmd.symbol,
                cmd.command
            );
        }
    }
    assert_eq!(seen.len(), 237);
    for &flavour in AEGISUB_FLAVOURS {
        let file = read_aegisub_hotkey_file(&aegisub_fixture(flavour));
        assert_eq!(file.error, "", "{flavour}");
        assert_eq!(file.old_form, flavour == "3.1.3", "{flavour}");
        for hk in &file.hotkeys {
            assert!(
                seen.contains(hk.command.as_str()),
                "{flavour} {}",
                hk.command
            );
        }
    }
}

// parity: SettingsImport.EachAegisubFlavourImportsTheSameWay
#[test]
fn each_aegisub_flavour_imports_the_same_way() {
    for &flavour in AEGISUB_FLAVOURS {
        let plan = build_plan(
            &[aegisub(&aegisub_fixture(flavour))],
            &linux_host(),
            &PlanOptions::default(),
        );
        assert_eq!(
            row_of(&plan, "file:hotkey.json").disposition,
            Disposition::Read,
            "{flavour}"
        );
        assert_eq!(
            row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G").disposition,
            Disposition::Unchanged,
            "{flavour}"
        );
        let keyframes = row_of(&plan, "shortcut:GLOBAL_SAVE_KEYFRAMES:G");
        assert_eq!(keyframes.disposition, Disposition::Change, "{flavour}");
        assert_eq!(
            keyframes.value,
            Some(SettingValue::Text("Ctrl-Shift-K".to_owned())),
            "{flavour}"
        );
        assert!(keyframes.proposed_import, "{flavour}");
        assert_eq!(
            row_of(&plan, "shortcut:GLOBAL_NEXT_FRAME:V").value,
            Some(SettingValue::Text("Right".to_owned())),
            "{flavour}"
        );
        assert_eq!(
            row_of(&plan, "shortcut:AUDIO_STOP:A").value,
            Some(SettingValue::Text("H".to_owned())),
            "{flavour}"
        );
        assert_eq!(
            row_of(&plan, "shortcut:GRID_MOVE_UP:S").disposition,
            Disposition::Unchanged,
            "{flavour}"
        );
        assert_eq!(
            row_of(&plan, "shortcut:GRID_MOVE_DOWN:S").disposition,
            Disposition::Unchanged,
            "{flavour}"
        );
        assert_eq!(
            row_of(
                &plan,
                "aegisub:Translation Assistant:tool/translation_assistant/preview:F8"
            )
            .reason,
            "HikariSub has no Translation Assistant",
            "{flavour}"
        );
    }
}

// parity: SettingsImport.AegisubContextsPickThePanel
#[test]
fn aegisub_contexts_pick_the_panel() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Default": {"video/frame/next": ["Ctrl-KP_6"], "edit/line/copy": ["Ctrl-C"]},
                "Video": {"video/frame/next": ["Right"]},
                "Subtitle Grid": {"video/frame/next/keyframe": ["Shift-Right"], "grid/move/up": ["Alt-KP_8"],
                                  "edit/clear": ["Ctrl-Delete"], "edit/clear/text": ["Ctrl-Shift-Delete"],
                                  "grid/tag/cycle_hiding": ["Ctrl-F8"], "grid/tags/show": ["Ctrl-F9"],
                                  "grid/tags/simplify": ["Ctrl-F10"], "grid/tags/hide": ["Ctrl-F11"]},
                "Subtitle Edit Box": {"edit/color/primary": ["Alt-1"]},
                "Audio": {"time/length/increase": ["KP_Add"]},
                "Always": {"time/next": ["KP_2"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_NEXT_FRAME:G").value,
        Some(SettingValue::Text("Ctrl-Num 6".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_NEXT_FRAME:V").value,
        Some(SettingValue::Text("Right".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GRID_COPY:S").value,
        Some(SettingValue::Text("Ctrl-C".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_GO_TO_NEXT_KEYFRAME:S").value,
        Some(SettingValue::Text("Shift-Right".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GRID_MOVE_UP:S").value,
        Some(SettingValue::Text("Alt-Num 8".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_REMOVE_TEXT:S").value,
        Some(SettingValue::Text("Ctrl-Delete".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_REMOVE_TEXT_KEEP_TAGS:S").value,
        Some(SettingValue::Text("Ctrl-Shift-Delete".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_HIDE_TAGS:S").value,
        Some(SettingValue::Text("Ctrl-F8".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_GRID_TAGS_SHOW:S").value,
        Some(SettingValue::Text("Ctrl-F9".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_GRID_TAGS_REPLACE:S").value,
        Some(SettingValue::Text("Ctrl-F10".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_GRID_TAGS_HIDE:S").value,
        Some(SettingValue::Text("Ctrl-F11".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:EDITBOX_CHANGE_COLOR_PRIMARY:E").value,
        Some(SettingValue::Text("Alt-1".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_END_FRAME_LATER:A").value,
        Some(SettingValue::Text("Num +".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:AUDIO_NEXT:A").value,
        Some(SettingValue::Text("Num 2".to_owned()))
    );
}

// parity: SettingsImport.AegisubSplitAtCursorGoesToTheLineEditor
#[test]
fn aegisub_split_at_cursor_goes_to_the_line_editor() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Default": {"edit/line/split/estimate": ["Ctrl-F5"], "edit/line/split/video": ["Ctrl-F7"],
                            "edit/line/split/after": ["Ctrl-Shift-D"]},
                "Subtitle Edit Box": {"edit/line/split/preserve": ["Ctrl-F6"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "shortcut:EDITBOX_SPLIT_AT_CURSOR_ESTIMATE:E").value,
        Some(SettingValue::Text("Ctrl-F5".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:EDITBOX_SPLIT_AT_CURSOR_KEEP:E").value,
        Some(SettingValue::Text("Ctrl-F6".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:EDITBOX_SPLIT_AT_CURSOR_VIDEO:E").value,
        Some(SettingValue::Text("Ctrl-F7".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "aegisub:Default:edit/line/split/after:Ctrl-Shift-D").reason,
        "HikariSub has no such command"
    );
}

// parity: SettingsImport.AegisubRevertAndInsertOriginalGoToTheLineAsItWas
#[test]
fn aegisub_revert_and_insert_original_go_to_the_line_as_it_was() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Subtitle Edit Box": {"edit/revert": ["Ctrl-F8"], "edit/insert_original": ["Ctrl-F9"],
                                      "tool/translation_assistant/insert_original": ["Ctrl-F10"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "shortcut:EDITBOX_REVERT_LINE:E").value,
        Some(SettingValue::Text("Ctrl-F8".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:EDITBOX_INSERT_AS_IT_WAS:E").value,
        Some(SettingValue::Text("Ctrl-F9".to_owned()))
    );
    assert_eq!(
        row_of(
            &plan,
            "aegisub:Subtitle Edit Box:tool/translation_assistant/insert_original:Ctrl-F10"
        )
        .reason,
        "HikariSub has no Translation Assistant"
    );
}

// parity: SettingsImport.AegisubKaraokeSplitAndJoinGoToTheGrid
#[test]
fn aegisub_karaoke_split_and_join_go_to_the_grid() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Default": {"edit/line/split/by_karaoke": ["Ctrl-K"]},
                "Subtitle Grid": {"edit/line/join/as_karaoke": ["Ctrl-Shift-K"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_SPLIT_BY_KARAOKE:G").value,
        Some(SettingValue::Text("Ctrl-K".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_JOIN_AS_KARAOKE:S").value,
        Some(SettingValue::Text("Ctrl-Shift-K".to_owned()))
    );
}

// parity: SettingsImport.AegisubVideoControlsImportToTheirCommands
#[test]
fn aegisub_video_controls_import_to_their_commands() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Video": {"video/jump": ["Ctrl-J"], "video/zoom/50": ["F5"], "video/zoom/100": ["F6"],
                          "video/zoom/200": ["F7"], "video/zoom/in": ["Alt-KP_Add"], "video/zoom/out": ["Alt-KP_Subtract"],
                          "video/frame/next/boundary": ["Alt-Right"], "video/frame/prev/boundary": ["Alt-Left"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_JUMP_TO:V").value,
        Some(SettingValue::Text("Ctrl-J".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_VIDEO_ZOOM_50:V").value,
        Some(SettingValue::Text("F5".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_VIDEO_ZOOM_100:V").value,
        Some(SettingValue::Text("F6".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_VIDEO_ZOOM_200:V").value,
        Some(SettingValue::Text("F7".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_VIDEO_ZOOM_IN:V").value,
        Some(SettingValue::Text("Alt-Num +".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_VIDEO_ZOOM_OUT:V").value,
        Some(SettingValue::Text("Alt-Num -".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_NEXT_SUBTITLE_BOUNDARY:V").value,
        Some(SettingValue::Text("Alt-Right".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY:V").value,
        Some(SettingValue::Text("Alt-Left".to_owned()))
    );
}

// parity: SettingsImport.AegisubCommandsAndKeysHikariSubLacksAreListed
#[test]
fn aegisub_commands_and_keys_hikari_sub_lacks_are_listed() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Default": {"help/website": ["F11"], "made/up": ["F10"], "subtitle/open": ["Escape"],
                            "app/display/full": ["Ctrl-F11"]},
                "Translation Assistant": {"audio/play/selection": ["End"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "aegisub:Default:help/website:F11").disposition,
        Disposition::Unresolved
    );
    assert_eq!(
        row_of(&plan, "aegisub:Default:help/website:F11").reason,
        "HikariSub has no such command"
    );
    assert_eq!(
        row_of(&plan, "aegisub:Default:made/up:F10").reason,
        "not an Aegisub command HikariSub knows"
    );
    assert_eq!(
        row_of(&plan, "aegisub:Default:subtitle/open:Escape").reason,
        "HikariSub has no such key"
    );
    assert!(
        row_of(&plan, "aegisub:Default:app/display/full:Ctrl-F11")
            .reason
            .contains("retired")
    );
    assert_eq!(
        row_of(
            &plan,
            "aegisub:Translation Assistant:audio/play/selection:End"
        )
        .reason,
        "HikariSub has no Translation Assistant"
    );
}

// parity: SettingsImport.ASecondAegisubKeyTakesTheAltCommandAndAThirdIsListed
#[test]
fn a_second_aegisub_key_takes_the_alt_command_and_a_third_is_listed() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Audio": {"audio/commit": ["Ctrl-Enter", "Ctrl-G"], "audio/play/selection": ["S", "Space"],
                          "audio/play/toggle": ["B"]},
                "Always": {"audio/commit": ["KP_Enter"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&plan, "shortcut:AUDIO_COMMIT:A").value,
        Some(SettingValue::Text("Ctrl-Enter".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:AUDIO_COMMIT_ALT:A").value,
        Some(SettingValue::Text("Ctrl-G".to_owned()))
    );
    let third = row_of(&plan, "aegisub:Always:audio/commit:KP_Enter");
    assert_eq!(third.disposition, Disposition::Superseded);
    assert!(third.reason.contains("one key per command"));
    assert_eq!(
        row_of(&plan, "shortcut:AUDIO_PLAY:A").value,
        Some(SettingValue::Text("S".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "shortcut:AUDIO_PLAY_ALT:A").value,
        Some(SettingValue::Text("Space".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "aegisub:Audio:audio/play/toggle:B").disposition,
        Disposition::Superseded
    );
}

// parity: SettingsImport.AegisubKeysThatClashAreShown
#[test]
fn aegisub_keys_that_clash_are_shown() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Default": {"video/play": ["Ctrl-P"], "subtitle/open": ["Ctrl-O"]},
                "Subtitle Grid": {"subtitle/save/as": ["Ctrl-O"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    let play = row_of(&plan, "shortcut:GLOBAL_PLAY_PAUSE:G");
    assert!(play.proposed_import);
    assert!(
        play.reason
            .contains("the default binding of GLOBAL_QUICK_OPEN has these keys")
    );
    let quick_open = row_of(&plan, "shortcut:GLOBAL_QUICK_OPEN:G");
    assert_eq!(quick_open.disposition, Disposition::Change);
    assert_eq!(quick_open.value, Some(SettingValue::Text(String::new())));
    assert!(quick_open.proposed_import);
    assert!(quick_open.reason.contains("video/play (Default, Ctrl-P)"));
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS_AS:S").value,
        Some(SettingValue::Text("Ctrl-O".to_owned()))
    );

    let grid = build_plan(
        &[aegisub(
            r#"{
                "Default": {"edit/line/copy": ["Ctrl-K"]},
                "Subtitle Grid": {"edit/line/cut": ["Ctrl-K"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&grid, "shortcut:GRID_CUT:S").value,
        Some(SettingValue::Text("Ctrl-K".to_owned()))
    );
    assert_eq!(
        row_of(&grid, "aegisub:Default:edit/line/copy:Ctrl-K").disposition,
        Disposition::Superseded
    );

    let mut users = linux_host();
    let mut mine = HotkeyMap::new();
    load_default_hotkeys(&mut mine, false);
    mine.entry(HotkeyKey {
        id: hotkey_id_of("GLOBAL_HISTORY").unwrap(),
        window: HotkeyWindow::Global,
    })
    .or_default()
    .accel = "Ctrl-Alt-H".to_owned();
    users.values.insert(
        HOTKEYS_SETTING.to_owned(),
        SettingValue::List(hotkey_lines(&mine, false)),
    );
    let conflict = build_plan(
        &[aegisub(r#"{"Default": {"edit/redo": ["Ctrl-Alt-H"]}}"#)],
        &users,
        &PlanOptions::default(),
    );
    let redo = row_of(&conflict, "shortcut:GLOBAL_REDO:G");
    assert!(!redo.proposed_import);
    assert!(
        redo.reason
            .contains("your binding of GLOBAL_HISTORY has these keys")
    );
}

// parity: SettingsImport.DefaultsAegisubLeavesUnboundCanBeUnbound
#[test]
fn defaults_aegisub_leaves_unbound_can_be_unbound() {
    let plan = build_plan(
        &[aegisub(r#"{"Default": {"subtitle/open": ["Ctrl-O"]}}"#)],
        &linux_host(),
        &PlanOptions::default(),
    );
    let save = row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G");
    assert_eq!(save.disposition, Disposition::Missing);
    assert!(save.selectable);
    assert!(!save.proposed_import);
    assert!(plan.row("shortcut:GLOBAL_QUICK_OPEN:G").is_none());
}

// parity: SettingsImport.AnAegisubImportWritesItsChosenRows
#[test]
fn an_aegisub_import_writes_its_chosen_rows() {
    let plan = build_plan(
        &[aegisub(
            r#"{
                "Video": {"video/frame/next": ["Ctrl-Right"]},
                "Audio": {"audio/commit": ["Ctrl-Enter"]}
            }"#,
        )],
        &linux_host(),
        &PlanOptions::default(),
    );
    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    let mut map = HotkeyMap::new();
    read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
    read_hotkey_lines(
        &mut map,
        string_list(&profile.values[AUDIO_HOTKEYS_SETTING]),
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("GLOBAL_NEXT_FRAME").unwrap(),
            window: HotkeyWindow::Video,
        }]
            .accel,
        "Ctrl-Right"
    );
    assert_eq!(
        map[&HotkeyKey {
            id: AUDIO_COMMIT_ID,
            window: HotkeyWindow::Audio,
        }]
            .accel,
        "Ctrl-Enter"
    );

    let broken = build_plan(
        &[aegisub("{\"Default\": ")],
        &linux_host(),
        &PlanOptions::default(),
    );
    assert_eq!(
        row_of(&broken, "file:hotkey.json").disposition,
        Disposition::Unresolved
    );
}

// parity: SettingsImport.EveryWorksheetOptionReachesADestinationOrADisposition
#[test]
fn every_worksheet_option_reaches_a_destination_or_a_disposition() {
    let mut main_body = String::new();
    let mut audio_body = String::new();
    for def in SETTING_DEFINITIONS {
        if def.legacy_key.is_empty() {
            continue;
        }
        let line = format!("{}={}\r\n", def.legacy_key, sample_raw(def));
        if def.legacy_audio_file {
            audio_body.push_str(&line);
        } else {
            main_body.push_str(&line);
        }
    }
    let plan = build_plan(
        &[config(&main_body), audio_config(&audio_body)],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let rows = csv_rows("docs/proposals/settings-migration-map/options.csv");
    assert_eq!(rows.len(), 207);
    let mut audio = 0;
    for csv in &rows {
        let key = &csv[1];
        if csv[2] == "AudioConfig.txt" {
            audio += 1;
        }
        let def = find_legacy_setting(key);
        if key == "EDITOR_ON" {
            assert!(def.is_none());
            assert!(is_retired_option(key));
            continue;
        }
        let def = def.unwrap_or_else(|| panic!("missing legacy setting {key}"));
        assert_eq!(def.legacy_audio_file, csv[2] == "AudioConfig.txt", "{key}");
        let found = rows_keyed(&plan, key);
        assert_eq!(found.len(), 1, "{key}");
        let row = found[0];
        assert_eq!(row.destination, def.id, "{key}");
        let source_file = row.source.split(':').next().unwrap_or("");
        assert_eq!(
            source_file,
            if def.legacy_audio_file {
                "Config/AudioConfig.txt"
            } else {
                "Config/Config.txt"
            },
            "{key}"
        );
        if key == "PROGRAM_THEME" {
            assert_eq!(row.disposition, Disposition::Excluded);
            assert_eq!(csv[9], "exclude-accepted-theme");
        } else if key == "TOOLBAR_IDS" || key == "TOOLBAR_ALIGNMENT" {
            assert_eq!(row.disposition, Disposition::Retired, "{key}");
            assert!(row.reason.contains("no main toolbar"));
        } else if key == "UPDATER_CHECK_FOR_STABLE" {
            assert_eq!(row.disposition, Disposition::Retired);
            assert!(row.reason.contains("build's default"));
        } else {
            assert_eq!(row.disposition, Disposition::Change, "{key} {}", row.reason);
            assert!(row.selectable, "{key}");
            assert!(row.proposed_import, "{key}");
            assert!(row.value.is_some(), "{key}");
        }
    }
    assert_eq!(audio, 34);

    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    for def in SETTING_DEFINITIONS {
        if def.legacy_key.is_empty() {
            continue;
        }
        let value = profile.values.get(def.id);
        if def.legacy_key == "PROGRAM_THEME" || is_retired_option(def.legacy_key) {
            assert!(value.is_none(), "{}", def.id);
            continue;
        }
        let value = value.unwrap_or_else(|| panic!("missing value for {}", def.id));
        match def.setting_type {
            SettingType::Bool => {
                let default_bool = matches!(def.default, DefaultValue::Bool(true));
                assert_eq!(*value, SettingValue::Bool(!default_bool), "{}", def.id);
            }
            SettingType::Int => {
                let expected = if def.legacy_key == "AUDIO_SPECTRUM_NON_LINEAR_ON"
                    || def.legacy_key == "GRID_HIDE_TAGS"
                {
                    1
                } else if let DefaultValue::Int(v) = def.default {
                    v + 7
                } else {
                    unreachable!()
                };
                assert_eq!(*value, SettingValue::Int(expected), "{}", def.id);
            }
            SettingType::String => {
                if let DefaultValue::Text(s) = def.default {
                    assert_eq!(*value, SettingValue::Text(format!("{s}x")), "{}", def.id);
                }
            }
            SettingType::StringList => {
                assert_eq!(
                    *value,
                    SettingValue::List(vec!["a".to_owned(), String::new(), "b".to_owned()]),
                    "{}",
                    def.id
                );
            }
        }
    }
    assert_eq!(
        legacy_table("{\n\ta\n\n\tb\n}", TableMode::Strtok),
        vec!["a".to_owned(), "b".to_owned()]
    );
    assert_eq!(
        legacy_table("{\n\ta\n\n\tb\n}", TableMode::ReturnEmptyAll),
        vec!["a".to_owned(), String::new(), "b".to_owned()]
    );
}

// parity: SettingsImport.OptionsTheFilesLeaveOutAreMissingWithTheCurrentValueKept
#[test]
fn options_the_files_leave_out_are_missing_with_the_current_value_kept() {
    let plan = build_plan(
        &[config(&format!("{}GRID_FONT=Arial\r\n", padding()))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let font = row_of(&plan, "setting:grid.font");
    assert_eq!(font.disposition, Disposition::Change);
    for def in SETTING_DEFINITIONS {
        if def.legacy_key.is_empty()
            || def.legacy_key == "GRID_FONT"
            || def.legacy_key.starts_with("EDITBOX_TAG_BUTTON_VALUE")
        {
            continue;
        }
        let id = format!("setting:{}", def.id);
        if def.disposition == SettingDisposition::Excluded || is_retired_option(def.legacy_key) {
            assert!(plan.row(&id).is_none(), "{}", def.id);
            continue;
        }
        let row = row_of(&plan, &id);
        assert_eq!(row.disposition, Disposition::Missing, "{}", def.id);
        assert!(!row.selectable, "{}", def.id);
        assert!(row.value.is_none(), "{}", def.id);
    }
}

// parity: SettingsImport.LegacyStableOnlyLeavesTheBuildsDefault
#[test]
fn legacy_stable_only_leaves_the_builds_default() {
    let prerelease = Destination {
        defaults: Defaults::for_build(true),
        ..linux_host()
    };
    let plan = build_plan(
        &[config(&format!(
            "{}UPDATER_CHECK_FOR_STABLE=true\r\n",
            padding()
        ))],
        &prerelease,
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&plan, "setting:UPDATER_CHECK_FOR_STABLE").disposition,
        Disposition::Retired
    );
    let profile = apply_plan(&plan, &proposed_rows(&plan), &prerelease);
    assert!(!profile.values.contains_key("updater.checkForStable"));
    let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::for_build(true));
    for (id, value) in &profile.values {
        settings.set(id, value.clone()).unwrap();
    }
    assert!(!settings.boolean("updater.checkForStable"));
}

// parity: SettingsImport.DictionaryLanguageBecomesThePrimaryLanguage
#[test]
fn dictionary_language_becomes_the_primary_language() {
    let plan = build_plan(
        &[config(&format!("{}DICTIONARY_LANGUAGE=pl\r\n", padding()))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let language = row_of(&plan, "setting:editor.dictionaryLanguage");
    assert_eq!(language.disposition, Disposition::Change);
    assert_eq!(language.value, Some(SettingValue::Text("pl".to_owned())));
    assert_eq!(
        find_legacy_setting("DICTIONARY_LANGUAGE").unwrap().id,
        "editor.dictionaryLanguage"
    );
}

// parity: SettingsImport.EveryWorksheetActionReachesADestinationOrADisposition
#[test]
fn every_worksheet_action_reaches_a_destination_or_a_disposition() {
    let mut main_body = String::new();
    let mut audio_body = String::new();
    for action in hotkey_actions() {
        let window = hotkey_window_of(action.id);
        let line = format!(
            "{} {}=Ctrl-Alt-Shift-F12\r\n",
            action.symbol,
            window.letter()
        );
        if window == HotkeyWindow::Audio {
            audio_body.push_str(&line);
        } else {
            main_body.push_str(&line);
        }
    }
    let plan = build_plan(
        &[hotkeys(&main_body), audio_hotkeys(&audio_body)],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let rows = csv_rows("docs/proposals/settings-migration-map/actions.csv");
    assert_eq!(rows.len(), 243);
    for csv in &rows {
        let symbol = &csv[0];
        let id: i32 = csv[1].parse().unwrap();
        assert_eq!(hotkey_id_of(symbol), Some(id), "{symbol}");
        let window = hotkey_window_of(id);
        let row_id = format!("shortcut:{symbol}:{}", window.letter());
        let row = row_of(&plan, &row_id);
        assert_eq!(row.binding, Some(HotkeyKey { id, window }), "{symbol}");
        assert_eq!(
            row.destination,
            format!("{symbol} ({})", hotkey_window_name(window))
        );
        if is_retired_hotkey(id) {
            assert_eq!(row.disposition, Disposition::Retired, "{symbol}");
            assert!(!row.selectable);
        } else {
            assert_eq!(
                row.disposition,
                Disposition::Change,
                "{symbol} {}",
                row.reason
            );
            assert_eq!(
                row.value,
                Some(SettingValue::Text("Ctrl-Alt-Shift-F12".to_owned())),
                "{symbol}"
            );
            assert!(row.selectable, "{symbol}");
        }
    }
    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    let mut map = HotkeyMap::new();
    read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
    read_hotkey_lines(
        &mut map,
        string_list(&profile.values[AUDIO_HOTKEYS_SETTING]),
    );
    let mut bound = 0usize;
    let mut expected_non_retired = 0usize;
    for action in hotkey_actions() {
        let key = HotkeyKey {
            id: action.id,
            window: hotkey_window_of(action.id),
        };
        if is_retired_hotkey(action.id) {
            assert!(!map.contains_key(&key), "{}", action.symbol);
            continue;
        }
        expected_non_retired += 1;
        let binding = map
            .get(&key)
            .unwrap_or_else(|| panic!("missing binding for {}", action.symbol));
        if binding.accel == "Ctrl-Alt-Shift-F12" {
            bound += 1;
        }
    }
    assert_eq!(bound, expected_non_retired);
    assert!(bound >= 478);
}

// parity: SettingsImport.ConfigRecordsAreReadAsSetRawOptionsReadsThem
#[test]
fn config_records_are_read_as_set_raw_options_reads_them() {
    let f = read_config_file(
        "[HikariSub v0.0.1]\n  GRID_FONT  = Arial \n\nSUBS_RECENT_FILES={\n\ta\n\tb\n}\nNO_EQUALS\n___Program Crashed___",
    );
    assert_eq!(f.header, "HikariSub v0.0.1");
    assert!(f.crashed);
    assert!(!f.converted);
    assert_eq!(f.records.len(), 3);
    assert_eq!(f.records[0].label, "GRID_FONT");
    assert_eq!(f.records[0].value, " Arial");
    assert_eq!(f.records[0].line, 2);
    assert_eq!(f.records[1].label, "SUBS_RECENT_FILES");
    assert_eq!(f.records[1].value, "{\n\ta\n\tb\n}");
    assert_eq!(f.records[1].line, 4);
    assert_eq!(f.records[2].label, "NO_EQUALS");
    assert_eq!(f.records[2].value, "");
    assert_eq!(f.count, 3);

    let open = read_config_file("[x v0.0.1]\nSUBS_RECENT_FILES={\n\ta\n");
    assert!(open.records.is_empty());
    assert_eq!(open.unterminated_block, "SUBS_RECENT_FILES={\n\ta\n");
}

// parity: SettingsImport.CrlfIsAcceptedOnEveryPlatform
#[test]
fn crlf_is_accepted_on_every_platform() {
    let body = format!(
        "{}SUBS_RECENT_FILES={{\r\n\ta.ass\r\n\tb.ass\r\n}}\r\nGRID_FONT=Arial\r\n",
        padding()
    );
    for by in [ReadBy::Windows, ReadBy::Linux] {
        let plan = build_plan(&[config(&body)], &linux_host(), &read_by(by));
        assert_eq!(
            row_of(&plan, "setting:recent.subtitles").value,
            Some(SettingValue::List(vec![
                "a.ass".to_owned(),
                "b.ass".to_owned()
            ]))
        );
        assert_eq!(
            row_of(&plan, "setting:recent.subtitles").disposition,
            Disposition::Change
        );
        assert_eq!(
            row_of(&plan, "setting:grid.font").value,
            Some(SettingValue::Text("Arial".to_owned()))
        );

        let text = decode_settings_text(&config(&body).bytes, by, None);
        let decoded = text.text.as_deref().unwrap();
        assert!(!decoded.contains('\r'));
        assert!(text.evidence.crlf);
        let file = read_config_file(decoded);
        assert!(file.unterminated_block.is_empty());

        let mut utf16 = vec![0xFFu8, 0xFE];
        for b in format!("{HEADER}{body}").bytes() {
            utf16.push(b);
            utf16.push(0);
        }
        let wide = decode_settings_text(&utf16, by, None);
        assert!(!wide.text.as_deref().unwrap().contains('\r'));

        let keys = build_plan(
            &[hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n")],
            &linux_host(),
            &read_by(by),
        );
        assert_eq!(
            row_of(&keys, "file:Config/Hotkeys.txt").raw,
            "[Kainote v0.9.0.1500]"
        );
        assert_eq!(
            row_of(&keys, "shortcut:GLOBAL_SAVE_SUBS:G").value,
            Some(SettingValue::Text("Ctrl-Alt-S".to_owned()))
        );
    }
    let linux = build_plan(&[config(&body)], &linux_host(), &read_by(ReadBy::Linux));
    assert!(
        row_of(&linux, "file:Config/Config.txt")
            .reason
            .contains("O3-linux-crlf-blocks")
    );
    let windows = build_plan(&[config(&body)], &linux_host(), &read_by(ReadBy::Windows));
    assert!(
        !row_of(&windows, "file:Config/Config.txt")
            .reason
            .contains("O3-linux-crlf-blocks")
    );
    let lf_body = format!("{}GRID_FONT=Arial\n", padding()).replace('\r', "");
    let lf = build_plan(
        &[config_with(&lf_body, "[HikariSub v0.0.1-rc.1]\n")],
        &linux_host(),
        &read_by(ReadBy::Linux),
    );
    assert!(
        !row_of(&lf, "file:Config/Config.txt")
            .reason
            .contains("O3-linux-crlf-blocks")
    );

    let lone = decode_settings_text(b"a\rb\r\nc\x1Ad", ReadBy::Linux, None);
    assert_eq!(lone.text.as_deref(), Some("a\rb\nc\x1Ad"));
    let ctrl_z = decode_settings_text(b"a\rb\r\nc\x1Ad", ReadBy::Windows, None);
    assert_eq!(ctrl_z.text.as_deref(), Some("a\rb\nc"));
}

// parity: SettingsImport.ShortConfigFileIsWhatEachBuildPutInEffect
#[test]
fn short_config_file_is_what_each_build_put_in_effect() {
    let body = "GRID_FONT=Arial\r\nSPELLCHECKER_ON=false\r\nGRID_HIDE_COLUMNS=4\r\n";
    let linux = build_plan(&[config(body)], &linux_host(), &read_by(ReadBy::Linux));
    assert_eq!(
        row_of(&linux, "superseded:Config/Config.txt:2").disposition,
        Disposition::Superseded
    );
    assert_eq!(
        row_of(&linux, "superseded:Config/Config.txt:3").disposition,
        Disposition::Superseded
    );
    assert!(linux.row("setting:grid.font").is_none());
    assert_eq!(
        row_of(&linux, "setting:grid.hideColumns").disposition,
        Disposition::Change
    );
    assert!(
        row_of(&linux, "file:Config/Config.txt")
            .reason
            .contains("10 or fewer")
    );
    let windows = build_plan(&[config(body)], &linux_host(), &read_by(ReadBy::Windows));
    for line in [2, 3, 4] {
        assert_eq!(
            row_of(&windows, &format!("superseded:Config/Config.txt:{line}")).disposition,
            Disposition::Superseded
        );
    }
    assert!(windows.row("setting:grid.hideColumns").is_none());
    assert!(proposed_rows(&windows).is_empty());
}

// parity: SettingsImport.LaterRecordsAndTheAudioResetSupersede
#[test]
fn later_records_and_the_audio_reset_supersede() {
    let plan = build_plan(
        &[config(&format!(
            "{}GRID_FONT=Arial\r\nGRID_FONT=Verdana\r\n",
            padding()
        ))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&plan, "setting:grid.font").value,
        Some(SettingValue::Text("Verdana".to_owned()))
    );
    assert_eq!(
        row_of(&plan, "superseded:Config/Config.txt:13").disposition,
        Disposition::Superseded
    );

    let reset = build_plan(
        &[
            config(&format!("{}AUDIO_DELAY=40\r\n", padding())),
            audio_config_with(
                &format!("{}AUDIO_VOLUME=20\r\n", padding()),
                "[HikariSub v0.0.0]\r\n",
            ),
        ],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&reset, "superseded:Config/Config.txt:13").disposition,
        Disposition::Superseded
    );
    assert_eq!(
        row_of(&reset, "setting:audio.volume").value,
        Some(SettingValue::Int(20))
    );
}

// parity: SettingsImport.TheNonLinearSpectrumSwitchBecomesTheSpeechCurve
#[test]
fn the_non_linear_spectrum_switch_becomes_the_speech_curve() {
    let plan = build_plan(
        &[config(&format!(
            "{}AUDIO_SPECTRUM_NON_LINEAR_ON=true\r\n",
            padding()
        ))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let curve = row_of(&plan, "setting:audio.spectrumCurve");
    assert_eq!(curve.disposition, Disposition::Change);
    assert_eq!(curve.value, Some(SettingValue::Int(1)));

    let off = build_plan(
        &[config(&format!(
            "{}AUDIO_SPECTRUM_NON_LINEAR_ON=false\r\n",
            padding()
        ))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&off, "setting:audio.spectrumCurve").value,
        Some(SettingValue::Int(0))
    );
}

// parity: SettingsImport.TheHideTagsSwitchAndSwapCharacterBecomeTheTagsMode
#[test]
fn the_hide_tags_switch_and_swap_character_become_the_tags_mode() {
    let mode_of = |records: &str| {
        let plan = build_plan(
            &[config(&format!("{}{records}", padding()))],
            &linux_host(),
            &read_by(ReadBy::Windows),
        );
        let mode = row_of(&plan, "setting:grid.tagsMode");
        assert!(
            mode.disposition == Disposition::Change || mode.disposition == Disposition::Unchanged
        );
        mode.value.clone()
    };
    assert_eq!(
        mode_of("GRID_HIDE_TAGS=false\r\nGRID_TAGS_SWAP_CHARACTER=\r\n"),
        Some(SettingValue::Int(0))
    );
    assert_eq!(
        mode_of("GRID_HIDE_TAGS=true\r\n"),
        Some(SettingValue::Int(1))
    );
    assert_eq!(
        mode_of("GRID_HIDE_TAGS=true\r\nGRID_TAGS_SWAP_CHARACTER=*\r\n"),
        Some(SettingValue::Int(1))
    );
    assert_eq!(
        mode_of("GRID_TAGS_SWAP_CHARACTER=\r\nGRID_HIDE_TAGS=true\r\n"),
        Some(SettingValue::Int(2))
    );
}

// parity: SettingsImport.MalformedValuesStayUnresolvedWithLegacysReading
#[test]
fn malformed_values_stay_unresolved_with_legacys_reading() {
    let plan = build_plan(
        &[config(&format!(
            "{}SPELLCHECKER_ON=yes\r\nGRID_FONT_SIZE=12px\r\nSUBS_RECENT_FILES=a.ass\r\nPROGRAM_LANGUAGE=1\r\n",
            padding()
        ))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let spell = row_of(&plan, "setting:editor.spellchecker");
    assert_eq!(spell.disposition, Disposition::Unresolved);
    assert!(!spell.selectable);
    assert_eq!(spell.raw, "yes");
    assert!(spell.reason.contains("GetBool"));
    let size = row_of(&plan, "setting:grid.fontSize");
    assert_eq!(size.disposition, Disposition::Unresolved);
    assert_eq!(size.value, Some(SettingValue::Int(12)));
    assert_eq!(
        row_of(&plan, "setting:recent.subtitles").disposition,
        Disposition::Unresolved
    );
    let language = row_of(&plan, "setting:program.language");
    assert_eq!(language.value, Some(SettingValue::Text(String::new())));
    assert!(language.reason.contains("hikarisubApp.cpp:331-336"));
}

// parity: SettingsImport.OldHeadersAreReadThroughConfigConvertersRenames
#[test]
fn old_headers_are_read_through_config_converters_renames() {
    assert!(config_needs_conversion("Kainote v0.8.0.1100"));
    assert!(!config_needs_conversion("Kainote v0.9.0.1142"));
    assert!(!config_needs_conversion("HikariSub v0.0.1-rc.1"));
    assert!(config_needs_conversion("HikariSub"));
    let body = format!(
        "{}GridFontName=Arial\r\nEditboxTagButton1=\\i1\x0CItalic\r\nToolbarIDs=PlayPause|NotAName\r\nAudioAutoCommit=false\r\n",
        padding()
    );
    let plan = build_plan(
        &[config_with(&body, "[Kainote v0.8.0.1100]\r\n")],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let font = row_of(&plan, "setting:grid.font");
    assert_eq!(font.value, Some(SettingValue::Text("Arial".to_owned())));
    assert!(font.reason.contains("renamed from GridFontName"));
    assert_eq!(
        row_of(&plan, "setting:editor.tagButton1").raw,
        "{\n\t\\i1\n\tItalic\n}"
    );
    let commit = rows_keyed(&plan, "AUDIO_AUTO_COMMIT");
    assert_eq!(commit.len(), 1);
    assert_eq!(commit[0].disposition, Disposition::Superseded);
    let toolbar = rows_keyed(&plan, "TOOLBAR_IDS");
    assert_eq!(toolbar.len(), 1);
    assert_eq!(toolbar[0].raw, "{\n\tVIDEO_PLAY_PAUSE\n\tNotAName\n}");
    assert_eq!(toolbar[0].disposition, Disposition::Retired);
    assert!(
        row_of(&plan, "file:Config/Config.txt")
            .reason
            .contains("ConfigConverter")
    );

    let current = build_plan(
        &[config(&format!("{}AudioAutoCommit=false\r\n", padding()))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let old = rows_keyed(&current, "AudioAutoCommit");
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].disposition, Disposition::Unresolved);
}

// parity: SettingsImport.ThemesAndColourKeysAreExcludedWithANotice
#[test]
fn themes_and_colour_keys_are_excluded_with_a_notice() {
    let mut o = read_by(ReadBy::Windows);
    o.theme_files = vec![
        "Themes/DarkSentro.txt".to_owned(),
        "Themes/Mine.txt".to_owned(),
    ];
    let plan = build_plan(
        &[config(&format!(
            "{}PROGRAM_THEME=Mine\r\nWINDOW_BACKGROUND=#102030\r\nWindowBackground=#000000\r\nNOT_AN_OPTION=1\r\n",
            padding()
        ))],
        &linux_host(),
        &o,
    );
    let theme = rows_keyed(&plan, "PROGRAM_THEME");
    assert_eq!(theme.len(), 1);
    assert_eq!(theme[0].disposition, Disposition::Excluded);
    assert!(!theme[0].selectable);
    for key in ["WINDOW_BACKGROUND", "WindowBackground"] {
        let colour = rows_keyed(&plan, key);
        assert_eq!(colour.len(), 1, "{key}");
        assert_eq!(colour[0].disposition, Disposition::Excluded, "{key}");
        assert!(
            colour[0]
                .reason
                .contains("per-colour theme settings are gone")
        );
    }
    for file in ["file:Themes/DarkSentro.txt", "file:Themes/Mine.txt"] {
        assert_eq!(row_of(&plan, file).disposition, Disposition::Excluded);
        assert!(
            row_of(&plan, file)
                .reason
                .contains("legacy themes are not imported")
        );
    }
    let unknown = rows_keyed(&plan, "NOT_AN_OPTION");
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].disposition, Disposition::Unresolved);
    assert_eq!(unknown[0].raw, "1");
    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    assert!(!profile.values.contains_key("program.theme"));
}

// parity: SettingsImport.RetiredOptionsAndActionsAreDroppedWithANotice
#[test]
fn retired_options_and_actions_are_dropped_with_a_notice() {
    let plan = build_plan(
        &[
            config(&format!(
                "{}TOOLBAR_IDS={{\n\tGLOBAL_SAVE_SUBS\n}}\r\nTOOLBAR_ALIGNMENT=2\r\n",
                padding()
            )),
            hotkeys(
                "GLOBAL_VIDEO_INDEXING G=Ctrl-Alt-I\r\n5015 S=Ctrl-Alt-J\r\nGLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW G=Ctrl-Shift-H\r\nGLOBAL_OPEN_DUMMY_AUDIO G=Ctrl-Alt-B\r\n",
            ),
        ],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    for key in ["TOOLBAR_IDS", "TOOLBAR_ALIGNMENT"] {
        let row = row_of(&plan, &format!("setting:{key}"));
        assert_eq!(row.disposition, Disposition::Retired, "{key}");
        assert!(!row.selectable);
    }
    for id in [
        "shortcut:GLOBAL_VIDEO_INDEXING:G",
        "shortcut:GLOBAL_VIDEO_INDEXING:S",
        "shortcut:GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW:G",
    ] {
        assert_eq!(row_of(&plan, id).disposition, Disposition::Retired, "{id}");
        assert!(row_of(&plan, id).reason.contains("retired"));
    }
    let blank = row_of(&plan, "shortcut:GLOBAL_OPEN_DUMMY_AUDIO:G");
    assert_eq!(blank.disposition, Disposition::Retired);
    assert!(blank.reason.contains("dummy video"), "{}", blank.reason);
    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    assert!(!profile.values.contains_key("toolbar.actions"));
    assert!(!profile.values.contains_key("toolbar.alignment"));
    assert!(!profile.values.contains_key(HOTKEYS_SETTING));
}

#[test]
fn retired_conversion_shortcuts_are_dropped_with_a_notice() {
    let plan = build_plan(
        &[hotkeys(
            "GLOBAL_CONVERT_TO_ASS G=F9\r\nGLOBAL_CONVERT_TO_SRT G=F8\r\nGLOBAL_CONVERT_TO_TMP G=Ctrl-F12\r\nGLOBAL_CONVERT_TO_MDVD G=F10\r\nGLOBAL_CONVERT_TO_MPL2 G=F11\r\nGLOBAL_SAVE_SUBS G=Ctrl-S\r\n",
        )],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let ass = row_of(&plan, "shortcut:GLOBAL_CONVERT_TO_ASS:G");
    assert_eq!(ass.disposition, Disposition::Retired);
    assert!(ass.reason.contains("Save as"), "{}", ass.reason);
    for symbol in [
        "GLOBAL_CONVERT_TO_SRT",
        "GLOBAL_CONVERT_TO_TMP",
        "GLOBAL_CONVERT_TO_MDVD",
        "GLOBAL_CONVERT_TO_MPL2",
    ] {
        let row = row_of(&plan, &format!("shortcut:{symbol}:G"));
        assert_eq!(row.disposition, Disposition::Retired, "{symbol}");
        assert!(row.reason.contains("Export as"), "{}", row.reason);
    }
    assert_ne!(
        row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G").disposition,
        Disposition::Retired
    );
}

// parity: SettingsImport.RetiredViewArrangementsAndEditorSwitchAreDroppedWithANotice
#[test]
fn retired_view_arrangements_and_editor_switch_are_dropped_with_a_notice() {
    let plan = build_plan(
        &[
            config(&format!("{}EDITOR_ON=0\r\n", padding())),
            hotkeys(
                "GLOBAL_VIEW_ALL G=Ctrl-1\r\nGLOBAL_VIEW_VIDEO G=Ctrl-2\r\nGLOBAL_VIEW_AUDIO G=Ctrl-3\r\n5034 G=Ctrl-4\r\nGLOBAL_VIEW_SUBS G=Ctrl-5\r\nGLOBAL_EDITOR G=Ctrl-E\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n",
            ),
        ],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let editor_on = row_of(&plan, "setting:EDITOR_ON");
    assert_eq!(editor_on.disposition, Disposition::Retired);
    assert!(!editor_on.selectable);
    assert!(
        editor_on.reason.contains("editor is always shown"),
        "{}",
        editor_on.reason
    );
    for symbol in [
        "GLOBAL_VIEW_ALL",
        "GLOBAL_VIEW_VIDEO",
        "GLOBAL_VIEW_AUDIO",
        "GLOBAL_VIEW_ONLY_VIDEO",
        "GLOBAL_VIEW_SUBS",
    ] {
        let row = row_of(&plan, &format!("shortcut:{symbol}:G"));
        assert_eq!(row.disposition, Disposition::Retired, "{symbol}");
        assert!(!row.selectable, "{symbol}");
        assert!(
            row.reason
                .contains("saved layouts replace the View arrangements"),
            "{}",
            row.reason
        );
    }
    let editor = row_of(&plan, "shortcut:GLOBAL_EDITOR:G");
    assert_eq!(editor.disposition, Disposition::Retired);
    assert!(
        editor.reason.contains("editor is always shown"),
        "{}",
        editor.reason
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G").disposition,
        Disposition::Change
    );
    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    assert!(!profile.values.contains_key("workspace.editorOn"));
    let mut map = HotkeyMap::new();
    read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("GLOBAL_SAVE_SUBS").unwrap(),
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Alt-S"
    );
    for symbol in ["GLOBAL_VIEW_ALL", "GLOBAL_VIEW_ONLY_VIDEO", "GLOBAL_EDITOR"] {
        assert!(
            !map.contains_key(&HotkeyKey {
                id: hotkey_id_of(symbol).unwrap(),
                window: HotkeyWindow::Global,
            }),
            "{symbol}"
        );
    }
}

#[test]
fn short_hotkey_file_imports_its_valid_bindings() {
    let plan = build_plan(
        &[hotkeys(
            "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nGRID_DUPLICATE_LINES S=Ctrl-D\r\nNOT_AN_ACTION G=Ctrl-K\r\nGLOBAL_UNDO G=\r\n",
        )],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let file = row_of(&plan, "file:Config/Hotkeys.txt");
    assert_eq!(file.disposition, Disposition::Read);
    assert!(file.reason.contains("C04-short-file"));
    let save = row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G");
    assert_eq!(save.disposition, Disposition::Change);
    assert_eq!(save.current, Some(SettingValue::Text("Ctrl-S".to_owned())));
    assert!(save.proposed_import);
    assert_eq!(
        row_of(&plan, "shortcut:GRID_DUPLICATE_LINES:S").disposition,
        Disposition::Unchanged
    );
    let unknown = row_of(&plan, "record:Config/Hotkeys.txt:4");
    assert_eq!(unknown.disposition, Disposition::Unresolved);
    assert_eq!(unknown.raw, "NOT_AN_ACTION G=Ctrl-K");
    let blank = row_of(&plan, "record:Config/Hotkeys.txt:5");
    assert_eq!(blank.disposition, Disposition::Unresolved);
    assert!(blank.reason.contains("no proof of unbinding"));
    let undo = row_of(&plan, "shortcut:GLOBAL_UNDO:G");
    assert_eq!(undo.disposition, Disposition::Missing);
    assert!(undo.selectable);
    assert!(!undo.proposed_import);
    assert!(undo.reason.contains("legacy added its default Ctrl-Z"));

    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    let mut map = HotkeyMap::new();
    read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("GLOBAL_SAVE_SUBS").unwrap(),
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Alt-S"
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("GLOBAL_UNDO").unwrap(),
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Z"
    );
    assert!(!profile.values.contains_key(AUDIO_HOTKEYS_SETTING));
}

#[test]
fn renamed_shortcuts_import_by_their_symbols() {
    let plan = build_plan(
        &[
            hotkeys(
                "GLOBAL_OPEN_ASS_PROPERTIES G=Ctrl-Alt-F2\r\nGLOBAL_OPEN_AUTO_SAVE G=Ctrl-Alt-F3\r\nEDITBOX_CHANGE_FONT E=Ctrl-Alt-F4\r\n",
            ),
            audio_hotkeys("AUDIO_COMMIT A=Ctrl-Alt-F5\r\nAUDIO_COMMIT_ALT A=Ctrl-Alt-F6\r\n"),
        ],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
    let mut map = HotkeyMap::new();
    read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
    read_hotkey_lines(
        &mut map,
        string_list(&profile.values[AUDIO_HOTKEYS_SETTING]),
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("GLOBAL_OPEN_ASS_PROPERTIES").unwrap(),
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Alt-F2"
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("GLOBAL_OPEN_AUTO_SAVE").unwrap(),
            window: HotkeyWindow::Global,
        }]
            .accel,
        "Ctrl-Alt-F3"
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("EDITBOX_CHANGE_FONT").unwrap(),
            window: HotkeyWindow::Editor,
        }]
            .accel,
        "Ctrl-Alt-F4"
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("AUDIO_COMMIT").unwrap(),
            window: HotkeyWindow::Audio,
        }]
            .accel,
        "Ctrl-Alt-F5"
    );
    assert_eq!(
        map[&HotkeyKey {
            id: hotkey_id_of("AUDIO_COMMIT_ALT").unwrap(),
            window: HotkeyWindow::Audio,
        }]
            .accel,
        "Ctrl-Alt-F6"
    );
    assert_eq!(
        hotkey_name(hotkey_id_of("AUDIO_COMMIT").unwrap()),
        Some("Apply changes")
    );
    assert_eq!(
        hotkey_name(hotkey_id_of("EDITBOX_CHANGE_FONT").unwrap()),
        Some("Choose font…")
    );
}

#[test]
fn empty_and_malformed_hotkey_files() {
    let empty = build_plan(&[hotkeys("")], &linux_host(), &read_by(ReadBy::Windows));
    assert_eq!(
        row_of(&empty, "file:Config/Hotkeys.txt").disposition,
        Disposition::Read
    );
    assert!(proposed_rows(&empty).is_empty());

    let no_header = build_plan(
        &[hotkeys_with("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n", "")],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&no_header, "file:Config/Hotkeys.txt").disposition,
        Disposition::Unresolved
    );
    assert_eq!(
        row_of(&no_header, "record:Config/Hotkeys.txt:1").disposition,
        Disposition::Unresolved
    );
    assert!(proposed_rows(&no_header).is_empty());

    let mixed = build_plan(
        &[hotkeys(
            "GLOBAL_SAVE_SUBS X=Ctrl-Alt-S\r\nGLOBAL_UNDO G=Ctrl-Bogus\r\n5000 S=Ctrl-Alt-W\r\n",
        )],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert!(
        row_of(&mixed, "record:Config/Hotkeys.txt:2")
            .reason
            .contains("no window letter")
    );
    let invalid = row_of(&mixed, "shortcut:GLOBAL_UNDO:G");
    assert_eq!(invalid.disposition, Disposition::Unresolved);
    assert!(invalid.reason.contains("\"Bogus\""));
    assert_eq!(
        row_of(&mixed, "shortcut:GLOBAL_SAVE_SUBS:S").value,
        Some(SettingValue::Text("Ctrl-Alt-W".to_owned()))
    );
}

#[test]
fn semantic_version_hotkey_header_is_read() {
    let own = read_hotkey_file(
        "[HikariSub v0.0.1-rc.1]\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n",
        false,
    );
    assert!(own.semantic_version);
    assert!(own.accepted);
    assert!(!own.converted);
    assert_eq!(own.version, 0);
    assert_eq!(own.records.len(), 1);
    for header in ["[HikariSub v1.2.3]\n", "[HikariSub v0.0.1-rc.1+build.7] \n"] {
        let f = read_hotkey_file(&format!("{header}GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n"), false);
        assert!(f.semantic_version, "{header}");
        assert!(f.accepted, "{header}");
        assert!(!f.converted, "{header}");
    }

    for by in [ReadBy::Windows, ReadBy::Linux] {
        let plan = build_plan(
            &[hotkeys_with(
                "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nNOT_AN_ACTION G=Ctrl-K\r\n",
                HEADER,
            )],
            &linux_host(),
            &read_by(by),
        );
        let file = row_of(&plan, "file:Config/Hotkeys.txt");
        assert_eq!(file.disposition, Disposition::Read);
        assert!(file.reason.contains("O3-hotkeys-semver-header"));
        let save = row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G");
        assert_eq!(save.disposition, Disposition::Change);
        assert_eq!(
            save.value,
            Some(SettingValue::Text("Ctrl-Alt-S".to_owned()))
        );
        assert_eq!(
            row_of(&plan, "record:Config/Hotkeys.txt:3").disposition,
            Disposition::Unresolved
        );
        let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
        let mut map = HotkeyMap::new();
        read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
        assert_eq!(
            map[&HotkeyKey {
                id: hotkey_id_of("GLOBAL_SAVE_SUBS").unwrap(),
                window: HotkeyWindow::Global,
            }]
                .accel,
            "Ctrl-Alt-S"
        );
    }

    let current = read_hotkey_file(
        "[Kainote v0.9.0.1500]\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n",
        false,
    );
    assert!(!current.semantic_version);
    assert_eq!(current.version, 1500);
    assert!(current.accepted);
    assert!(!current.converted);
    let old = read_hotkey_file("[Kainote v0.8.0.1100]\nPlayPause W=Space\n", false);
    assert!(old.accepted);
    assert!(old.converted);
    for header in [
        "[Kainote v0.8.0.487]\n",
        "[HikariSub v0.0]\n",
        "[HikariSub v1.2.3.x]\n",
    ] {
        let f = read_hotkey_file(&format!("{header}GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n"), false);
        assert!(!f.semantic_version, "{header}");
        assert!(!f.accepted, "{header}");
    }
    let outdated = build_plan(
        &[hotkeys_with(
            "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n",
            "[Kainote v0.8.0.487]\r\n",
        )],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&outdated, "file:Config/Hotkeys.txt").disposition,
        Disposition::Unresolved
    );
    assert_eq!(
        row_of(&outdated, "record:Config/Hotkeys.txt:2").disposition,
        Disposition::Unresolved
    );
    assert!(proposed_rows(&outdated).is_empty());
}

#[test]
fn old_hotkey_names_are_converted_and_absent_targets_stay_unresolved() {
    let plan = build_plan(
        &[hotkeys_with(
            "PlayPause W=Space\r\nPlus5SecondG G=Ctrl-Alt-Right\r\n",
            "[Kainote v0.8.0.1100]\r\n",
        )],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let play = row_of(&plan, "shortcut:VIDEO_PLAY_PAUSE:V");
    assert!(play.reason.contains("renamed from PlayPause"));
    assert_eq!(play.disposition, Disposition::Unchanged);
    let absent = row_of(&plan, "record:Config/Hotkeys.txt:3");
    assert_eq!(absent.disposition, Disposition::Unresolved);
    assert!(absent.reason.contains("GLOBAL_5_SECONDS_FORWARD"));
}

// parity: SettingsImport.ExitOnAltF4MovesToCloseWindowAndExitOnAnyOtherKeyStays
#[test]
fn exit_on_alt_f4_moves_to_close_window_and_exit_on_any_other_key_stays() {
    let has_row = |plan: &Plan, id: &str| plan.rows.iter().any(|r| r.id == id);
    for (body, header) in [
        ("GLOBAL_QUIT G=Alt-F4\r\n", BUILD_HEADER),
        ("Quit G=Alt-F4\r\n", "[Kainote v0.8.0.1100]\r\n"),
    ] {
        let plan = build_plan(
            &[hotkeys_with(body, header)],
            &linux_host(),
            &read_by(ReadBy::Windows),
        );
        let close = row_of(&plan, "shortcut:GLOBAL_CLOSE_WINDOW:G");
        assert_eq!(
            close.binding,
            Some(HotkeyKey {
                id: GLOBAL_CLOSE_WINDOW_ID,
                window: HotkeyWindow::Global,
            }),
            "{body}"
        );
        assert_eq!(close.destination, "GLOBAL_CLOSE_WINDOW (Global)");
        assert_eq!(close.value, Some(SettingValue::Text("Alt-F4".to_owned())));
        assert_eq!(close.disposition, Disposition::Unchanged);
        assert!(close.reason.contains("as Close window"), "{}", close.reason);
        assert!(!has_row(&plan, "shortcut:GLOBAL_QUIT:G"), "{body}");
    }

    for accel in ["Ctrl-Q", "Ctrl-Alt-F4"] {
        let plan = build_plan(
            &[hotkeys(&format!("GLOBAL_QUIT G={accel}\r\n"))],
            &linux_host(),
            &read_by(ReadBy::Windows),
        );
        let exit = row_of(&plan, "shortcut:GLOBAL_QUIT:G");
        assert_eq!(
            exit.binding,
            Some(HotkeyKey {
                id: GLOBAL_QUIT_ID,
                window: HotkeyWindow::Global,
            })
        );
        assert_eq!(exit.value, Some(SettingValue::Text(accel.to_owned())));
        assert_eq!(exit.disposition, Disposition::Change);
        assert!(exit.proposed_import, "{}", exit.reason);
        assert!(!exit.reason.contains("Close window"), "{}", exit.reason);
        let profile = apply_plan(&plan, &proposed_rows(&plan), &linux_host());
        let mut map = HotkeyMap::new();
        read_hotkey_lines(&mut map, string_list(&profile.values[HOTKEYS_SETTING]));
        let exit_key = HotkeyKey {
            id: GLOBAL_QUIT_ID,
            window: HotkeyWindow::Global,
        };
        let close_key = HotkeyKey {
            id: GLOBAL_CLOSE_WINDOW_ID,
            window: HotkeyWindow::Global,
        };
        assert_eq!(map[&exit_key].accel, accel);
        assert_eq!(map[&close_key].accel, "Alt-F4");
    }
}

// parity: SettingsImport.LaterBindingsSupersedeAndConflictsAreShown
#[test]
fn later_bindings_supersede_and_conflicts_are_shown() {
    let body = "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-Q\r\nGLOBAL_UNDO G=Ctrl-S\r\n";
    let plan = build_plan(&[hotkeys(body)], &linux_host(), &read_by(ReadBy::Windows));
    assert_eq!(
        row_of(&plan, "record:Config/Hotkeys.txt:2").disposition,
        Disposition::Superseded
    );
    assert_eq!(
        row_of(&plan, "shortcut:GLOBAL_SAVE_SUBS:G").value,
        Some(SettingValue::Text("Ctrl-Alt-Q".to_owned()))
    );
    let undo = row_of(&plan, "shortcut:GLOBAL_UNDO:G");
    assert_eq!(undo.disposition, Disposition::Change);
    assert!(!undo.reason.contains("the default binding of"));

    let mut users = linux_host();
    let mut mine = HotkeyMap::new();
    load_default_hotkeys(&mut mine, false);
    mine.entry(HotkeyKey {
        id: hotkey_id_of("GLOBAL_HISTORY").unwrap(),
        window: HotkeyWindow::Global,
    })
    .or_default()
    .accel = "Ctrl-Alt-H".to_owned();
    users.values.insert(
        HOTKEYS_SETTING.to_owned(),
        SettingValue::List(hotkey_lines(&mine, false)),
    );
    let conflict = build_plan(
        &[hotkeys("GLOBAL_REDO G=Ctrl-Alt-H\r\n")],
        &users,
        &read_by(ReadBy::Windows),
    );
    let redo = row_of(&conflict, "shortcut:GLOBAL_REDO:G");
    assert!(!redo.proposed_import);
    assert!(
        redo.reason
            .contains("your binding of GLOBAL_HISTORY has these keys")
    );
}

// parity: SettingsImport.MacroBindingsUseTheFileNameAndOrdinalAlias
#[test]
fn macro_bindings_use_the_file_name_and_ordinal_alias() {
    let mut d = linux_host();
    d.macro_problem = Some(Box::new(|alias: &str| {
        if alias == "dup.lua:1" {
            "two scripts are named dup.lua".to_owned()
        } else {
            String::new()
        }
    }));
    let plan = build_plan(
        &[hotkeys(
            "Script tools.lua-2=Ctrl-Shift-A\r\nScript dup.lua-1=Ctrl-Shift-B\r\nScript nameless=Ctrl-Shift-C\r\nScript blank.lua-1=\r\n",
        )],
        &d,
        &read_by(ReadBy::Windows),
    );
    let tools = row_of(&plan, "macro:Script tools.lua-2");
    assert_eq!(tools.kind, RowKind::Macro);
    assert_eq!(tools.destination, "tools.lua:2");
    assert_eq!(
        tools.value,
        Some(SettingValue::Text("Ctrl+Shift+A".to_owned()))
    );
    assert!(tools.proposed_import);
    assert!(
        row_of(&plan, "macro:Script dup.lua-1")
            .reason
            .contains("two scripts are named dup.lua")
    );
    assert_eq!(
        row_of(&plan, "record:Config/Hotkeys.txt:4").disposition,
        Disposition::Unresolved
    );
    assert_eq!(
        row_of(&plan, "record:Config/Hotkeys.txt:5").disposition,
        Disposition::Unresolved
    );

    let chosen = BTreeSet::from(["macro:Script tools.lua-2".to_owned()]);
    let profile = apply_plan(&plan, &chosen, &d);
    assert_eq!(
        profile.values[AUTOMATION_HOTKEYS_SETTING],
        SettingValue::List(vec!["Script tools.lua-2\tCtrl+Shift+A\t\t".to_owned()])
    );

    let bound = destination_of(&profile, d);
    let again = build_plan(
        &[hotkeys("Script tools.lua-2=Ctrl-Shift-Z\r\n")],
        &bound,
        &read_by(ReadBy::Windows),
    );
    assert!(!row_of(&again, "macro:Script tools.lua-2").proposed_import);
}

// parity: SettingsImport.ForeignAndMissingPathsAreReportedNotRepaired
#[test]
fn foreign_and_missing_paths_are_reported_not_repaired() {
    assert!(is_foreign_path("D:\\media\\a.ass", false));
    assert!(is_foreign_path("\\\\server\\share", false));
    assert!(!is_foreign_path("/home/u/a.ass", false));
    assert!(is_foreign_path("/home/u/a.ass", true));
    assert!(!is_foreign_path("D:\\media\\a.ass", true));

    let make_dest = || Destination {
        path_exists: Some(Box::new(|p: &str| p != "/gone/b.ass")),
        ..linux_host()
    };
    let d = make_dest();
    let body = format!(
        "{}SUBS_RECENT_FILES={{\n\tD:\\media\\a.ass\n\t/gone/b.ass\n\t/here/c.ass\n}}\r\nEXTERNAL_FONTS_DIRECTORY=D:\\fonts\r\n",
        padding()
    );
    let plan = build_plan(&[config(&body)], &d, &read_by(ReadBy::Windows));
    let recent = row_of(&plan, "setting:recent.subtitles");
    assert_eq!(recent.disposition, Disposition::Change);
    assert_eq!(
        recent.unresolved_paths,
        vec!["D:\\media\\a.ass".to_owned(), "/gone/b.ass".to_owned()]
    );
    assert_eq!(
        recent.value,
        Some(SettingValue::List(vec![
            "D:\\media\\a.ass".to_owned(),
            "/gone/b.ass".to_owned(),
            "/here/c.ass".to_owned(),
        ]))
    );
    let fonts = rows_keyed(&plan, "EXTERNAL_FONTS_DIRECTORY");
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].disposition, Disposition::Unresolved);
    assert!(!fonts[0].selectable);
    assert_eq!(fonts[0].unresolved_paths, vec!["D:\\fonts".to_owned()]);

    let first = apply_plan(&plan, &proposed_rows(&plan), &d);
    let after = destination_of(&first, make_dest());
    let second = build_plan(&[config(&body)], &after, &read_by(ReadBy::Windows));
    assert_eq!(
        row_of(&second, "setting:recent.subtitles").disposition,
        Disposition::Unchanged
    );
    assert_eq!(apply_plan(&second, &proposed_rows(&second), &after), first);
}

// parity: SettingsImport.ARendererThatIsNotInstalledStaysUnresolved
#[test]
fn a_renderer_that_is_not_installed_stays_unresolved() {
    let body = format!("{}VSFILTER_INSTANCE=vsfiltermod_textsub\r\n", padding());
    let no_csri = Destination {
        renderer_installed: Some(Box::new(|name: &str| name == "libass")),
        ..linux_host()
    };
    let plan = build_plan(&[config(&body)], &no_csri, &read_by(ReadBy::Windows));
    let row = row_of(&plan, "setting:video.subtitleProvider");
    assert_eq!(row.disposition, Disposition::Unresolved);
    assert!(!row.selectable);
    assert!(!row.proposed_import);
    assert!(row.reason.contains("not installed here"), "{}", row.reason);
    assert!(!proposed_rows(&plan).contains("setting:video.subtitleProvider"));
    let forced = BTreeSet::from(["setting:video.subtitleProvider".to_owned()]);
    assert!(
        !apply_plan(&plan, &forced, &no_csri)
            .values
            .contains_key("video.subtitleProvider")
    );
    let libass = build_plan(
        &[config(&format!(
            "{}VSFILTER_INSTANCE=libass\r\n",
            padding()
        ))],
        &no_csri,
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&libass, "setting:video.subtitleProvider").disposition,
        Disposition::Change
    );
    assert!(row_of(&libass, "setting:video.subtitleProvider").proposed_import);

    let package = Destination {
        windows_host: true,
        renderer_installed: Some(Box::new(|name: &str| {
            name == "libass" || name == "vsfiltermod_textsub"
        })),
        ..linux_host()
    };
    let installed = build_plan(&[config(&body)], &package, &read_by(ReadBy::Windows));
    assert_eq!(
        row_of(&installed, "setting:video.subtitleProvider").disposition,
        Disposition::Change
    );
    assert!(row_of(&installed, "setting:video.subtitleProvider").proposed_import);
    assert_eq!(
        apply_plan(&installed, &proposed_rows(&installed), &package).values["video.subtitleProvider"],
        SettingValue::Text("vsfiltermod_textsub".to_owned())
    );
    let xy = build_plan(
        &[config(&format!(
            "{}VSFILTER_INSTANCE=xy-vsfilter_textsub\r\n",
            padding()
        ))],
        &package,
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&xy, "setting:video.subtitleProvider").disposition,
        Disposition::Unresolved
    );
    assert!(!row_of(&xy, "setting:video.subtitleProvider").proposed_import);
    assert!(
        !apply_plan(&xy, &proposed_rows(&xy), &package)
            .values
            .contains_key("video.subtitleProvider")
    );
}

// parity: SettingsImport.CurrentChoicesAreKeptUnlessChosen
#[test]
fn current_choices_are_kept_unless_chosen() {
    let mut d = linux_host();
    d.values.insert(
        "grid.font".to_owned(),
        SettingValue::Text("Mine".to_owned()),
    );
    let plan = build_plan(
        &[config(&format!(
            "{}GRID_FONT=Arial\r\nGRID_FONT_SIZE=12\r\n",
            padding()
        ))],
        &d,
        &read_by(ReadBy::Windows),
    );
    let font = row_of(&plan, "setting:grid.font");
    assert_eq!(font.disposition, Disposition::Change);
    assert_eq!(font.current, Some(SettingValue::Text("Mine".to_owned())));
    assert!(!font.proposed_import);
    assert!(row_of(&plan, "setting:grid.fontSize").proposed_import);
    let mut chosen = proposed_rows(&plan);
    chosen.insert("setting:grid.font".to_owned());
    assert_eq!(
        apply_plan(&plan, &chosen, &d).values["grid.font"],
        SettingValue::Text("Arial".to_owned())
    );
    assert_eq!(
        apply_plan(&plan, &proposed_rows(&plan), &d).values["grid.font"],
        SettingValue::Text("Mine".to_owned())
    );
}

// parity: SettingsImport.TheOldPreviewTextDefaultImportsAsTheNewOne
#[test]
fn the_old_preview_text_default_imports_as_the_new_one() {
    let fresh = SettingValue::Text("光 Hikari 日本".to_owned());
    let plan = build_plan(
        &[config(&format!(
            "{}STYLE_PREVIEW_TEXT=Podgląd\r\n",
            padding()
        ))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let old = row_of(&plan, "setting:styles.previewText");
    assert_eq!(old.value, Some(fresh));
    assert_eq!(old.disposition, Disposition::Unchanged);
    let mine = build_plan(
        &[config(&format!("{}STYLE_PREVIEW_TEXT=Mine\r\n", padding()))],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    let chosen = row_of(&mine, "setting:styles.previewText");
    assert_eq!(chosen.value, Some(SettingValue::Text("Mine".to_owned())));
    assert!(chosen.proposed_import);
}

// parity: SettingsImport.TheAudioPanelArrangementIsLeftAsItIs
#[test]
fn the_audio_panel_arrangement_is_left_as_it_is() {
    let mut d = linux_host();
    let mine = SettingValue::List(vec!["goto".to_owned(), "sliders".to_owned()]);
    d.values
        .insert("audio.panelControls".to_owned(), mine.clone());
    let plan = build_plan(
        &[
            config(&format!("{}AUDIO_DELAY=40\r\n", padding())),
            audio_config_with(
                &format!("{}AUDIO_VOLUME=20\r\n", padding()),
                "[HikariSub v0.0.0]\r\n",
            ),
        ],
        &d,
        &read_by(ReadBy::Windows),
    );
    for row in &plan.rows {
        assert!(!row.id.contains("audio.panelControls"), "{}", row.id);
    }
    let imported = apply_plan(&plan, &proposed_rows(&plan), &d);
    assert_eq!(imported.values["audio.volume"], SettingValue::Int(20));
    assert_eq!(imported.values["audio.panelControls"], mine);
}

// parity: SettingsImport.RepeatedImportIsANoOpAndLaterEditsAreKept
#[test]
fn repeated_import_is_a_no_op_and_later_edits_are_kept() {
    let sources = vec![
        config(&format!(
            "{}GRID_FONT=Arial\r\nGRID_FONT_SIZE=12\r\n",
            padding()
        )),
        hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n"),
        source(SourceKind::Rules, "Config/Rules.txt", b"1\ta\tb\n"),
        source(
            SourceKind::UserDictionary,
            "Dictionary/UserDic.udic",
            "słowo\n".as_bytes(),
        ),
    ];
    let start = linux_host();
    let plan = build_plan(&sources, &start, &read_by(ReadBy::Windows));
    let mut chosen = proposed_rows(&plan);
    chosen.remove("setting:grid.fontSize");
    let imported = apply_plan(&plan, &chosen, &start);
    assert!(!imported.files.contains_key("rules.toml"));
    assert_eq!(
        imported.files["Dictionary/UserDic.udic"],
        "słowo\n".as_bytes()
    );
    let receipt = receipt_of(&plan, &chosen, "default");
    assert!(receipt.kept.contains("setting:grid.fontSize"));

    let opts = PlanOptions {
        read_by: ReadBy::Windows,
        previous: Some(&receipt),
        ..PlanOptions::default()
    };
    let after = destination_of(&imported, linux_host());
    let again = build_plan(&sources, &after, &opts);
    assert!(!row_of(&again, "setting:grid.fontSize").proposed_import);
    assert_eq!(
        row_of(&again, "setting:grid.font").disposition,
        Disposition::Unchanged
    );
    assert_eq!(
        row_of(&again, "collection:Dictionary/UserDic.udic").disposition,
        Disposition::Unchanged
    );
    assert_eq!(apply_plan(&again, &proposed_rows(&again), &after), imported);
    assert!(receipt_of(&again, &proposed_rows(&again), "default").same_identity(&receipt));

    let mut edited = destination_of(&imported, linux_host());
    edited.values.insert(
        "grid.font".to_owned(),
        SettingValue::Text("Edited".to_owned()),
    );
    let opts = PlanOptions {
        read_by: ReadBy::Windows,
        previous: Some(&receipt),
        ..PlanOptions::default()
    };
    let third = build_plan(&sources, &edited, &opts);
    let font = row_of(&third, "setting:grid.font");
    assert_eq!(font.disposition, Disposition::Change);
    assert!(!font.proposed_import);
    assert!(font.reason.contains("changed since the last import"));

    let mut changed = sources;
    changed[0] = config(&format!(
        "{}GRID_FONT=Verdana\r\nGRID_FONT_SIZE=12\r\n",
        padding()
    ));
    let opts = PlanOptions {
        read_by: ReadBy::Windows,
        previous: Some(&receipt),
        ..PlanOptions::default()
    };
    let fresh = build_plan(&changed, &after, &opts);
    let verdana = row_of(&fresh, "setting:grid.font");
    assert_eq!(verdana.disposition, Disposition::Change);
    assert!(verdana.proposed_import);
    assert!(!receipt_of(&fresh, &proposed_rows(&fresh), "default").same_identity(&receipt));
}

// parity: SettingsImport.CollectionsAreCarriedOverByteForByte
#[test]
fn collections_are_carried_over_byte_for_byte() {
    let mut d = linux_host();
    d.files.insert(
        "rules.toml".to_owned(),
        DestinationFile {
            bytes: b"mine".to_vec(),
            sha256: sha256_hex(b"mine"),
        },
    );
    d.bundled_dictionaries.insert("en_US".to_owned());
    let plan = build_plan(
        &[
            source(SourceKind::Dictionary, "Dictionary/en_US.dic", b"dic"),
            source(SourceKind::Dictionary, "Dictionary/en_US.aff", b"aff"),
            source(SourceKind::Dictionary, "Dictionary/pl_PL.dic", b"dic"),
        ],
        &d,
        &read_by(ReadBy::Windows),
    );
    let en = row_of(&plan, "collection:Dictionary/en_US");
    assert_eq!(
        en.files,
        vec![
            "Dictionary/en_US.dic".to_owned(),
            "Dictionary/en_US.aff".to_owned()
        ]
    );
    assert!(en.reason.contains("would shadow"));
    assert!(!en.proposed_import);
    assert_eq!(
        row_of(&plan, "collection:Dictionary/pl_PL").disposition,
        Disposition::Unresolved
    );
    let chosen = BTreeSet::from(["collection:Dictionary/en_US".to_owned()]);
    let p = apply_plan(&plan, &chosen, &d);
    assert_eq!(p.files["Dictionary/en_US.aff"], b"aff");
    assert!(!p.files.contains_key("Dictionary/pl_PL.dic"));
}

// parity: SettingsImport.TheRemovedFixMinorErrorsRulesAreRetired
#[test]
fn the_removed_fix_minor_errors_rules_are_retired() {
    let mut d = linux_host();
    d.files.insert(
        "rules.toml".to_owned(),
        DestinationFile {
            bytes: b"mine".to_vec(),
            sha256: sha256_hex(b"mine"),
        },
    );
    let plan = build_plan(
        &[
            source(SourceKind::Rules, "Config/Rules.txt", b"rules\r\n"),
            hotkeys("GLOBAL_MISSPELLS_REPLACER G=Ctrl-Alt-M\r\n"),
        ],
        &d,
        &read_by(ReadBy::Windows),
    );
    let rules = row_of(&plan, "file:Config/Rules.txt");
    assert_eq!(rules.disposition, Disposition::Retired);
    assert!(!rules.selectable);
    assert!(
        rules.reason.contains("Fix minor errors was removed"),
        "{}",
        rules.reason
    );
    assert!(plan.row("collection:rules.toml").is_none());
    assert!(plan.files.is_empty());
    let binding = row_of(&plan, "shortcut:GLOBAL_MISSPELLS_REPLACER:G");
    assert_eq!(binding.disposition, Disposition::Retired);
    assert!(
        binding.reason.contains("Fix minor errors") && binding.reason.contains("removed"),
        "{}",
        binding.reason
    );
    let profile = apply_plan(&plan, &proposed_rows(&plan), &d);
    assert_eq!(profile, profile_of(&d));
}

// parity: SettingsImport.AmbiguousEncodingNeedsAnExplicitInterpretation
#[test]
fn ambiguous_encoding_needs_an_explicit_interpretation() {
    let mut latin_bytes = format!("{HEADER}{}GRID_FONT=Caf", padding()).into_bytes();
    latin_bytes.push(0xE9);
    latin_bytes.extend_from_slice(b"\r\n");
    let latin = source(SourceKind::Config, "Config/Config.txt", latin_bytes);

    let plan = build_plan(
        std::slice::from_ref(&latin),
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert!(plan.ambiguous_encoding);
    assert_eq!(
        row_of(&plan, "file:Config/Config.txt").disposition,
        Disposition::Unresolved
    );
    assert!(plan.row("setting:grid.font").is_none());
    let mut o = read_by(ReadBy::Windows);
    o.interpretation = Some(Interpretation::Windows1252);
    let chosen = build_plan(std::slice::from_ref(&latin), &linux_host(), &o);
    assert!(!chosen.ambiguous_encoding);
    assert_eq!(
        row_of(&chosen, "setting:grid.font").value,
        Some(SettingValue::Text("Café".to_owned()))
    );
    assert!(
        row_of(&chosen, "file:Config/Config.txt")
            .reason
            .contains("Windows-1252")
    );

    let mut utf16 = vec![0xFFu8, 0xFE];
    for b in format!("{HEADER}{}GRID_FONT=Arial\r\n", padding()).bytes() {
        utf16.push(b);
        utf16.push(0);
    }
    let wide = build_plan(
        &[source(SourceKind::Config, "Config/Config.txt", utf16)],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    assert_eq!(
        row_of(&wide, "setting:grid.font").value,
        Some(SettingValue::Text("Arial".to_owned()))
    );
}

// parity: SettingsImport.PlanSourcesAreTheSnapshotsHashes
#[test]
fn plan_sources_are_the_snapshots_hashes() {
    let sources = vec![
        hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n"),
        config(&format!("{}GRID_FONT=Arial\r\n", padding())),
    ];
    let plan = build_plan(&sources, &linux_host(), &read_by(ReadBy::Windows));
    assert_eq!(
        plan.sources,
        vec![
            ("Config/Config.txt".to_owned(), sources[1].sha256.clone()),
            ("Config/Hotkeys.txt".to_owned(), sources[0].sha256.clone()),
        ]
    );
    assert_eq!(plan.mapping_version, MAPPING_VERSION);
}

#[test]
fn oversized_source_file_is_unresolved() {
    let oversized = source(
        SourceKind::Config,
        "Config/Config.txt",
        vec![b'a'; MAX_SOURCE_FILE_BYTES + 1],
    );
    let plan = build_plan(&[oversized], &linux_host(), &read_by(ReadBy::Windows));
    let row = row_of(&plan, "file:Config/Config.txt");
    assert_eq!(row.disposition, Disposition::Unresolved);
    assert!(!row.selectable);
    assert!(proposed_rows(&plan).is_empty());
}

#[test]
fn unsafe_relative_dictionary_paths_are_unresolved() {
    let plan = build_plan(
        &[
            source(SourceKind::Dictionary, "Dictionary/../evil.dic", b"dic"),
            source(SourceKind::Dictionary, "/etc/passwd.dic", b"dic"),
            source(SourceKind::Dictionary, "C:\\bad.dic", b"dic"),
        ],
        &linux_host(),
        &read_by(ReadBy::Windows),
    );
    for path in ["Dictionary/../evil.dic", "/etc/passwd.dic", "C:\\bad.dic"] {
        let row = row_of(&plan, &format!("file:{path}"));
        assert_eq!(row.disposition, Disposition::Unresolved, "{path}");
        assert!(!row.selectable, "{path}");
    }
    assert!(plan.files.is_empty());
    assert!(proposed_rows(&plan).is_empty());
    let _ = BTreeMap::<String, Vec<u8>>::new();
}
