use hikari_hotkeys::{HotkeyKey, HotkeyMap, HotkeyWindow, hotkey_id_of, read_hotkey_lines};
use hikari_settings::SettingValue;
use hikari_settings::migrations::{AUDIO_HOTKEYS_SETTING, HOTKEYS_SETTING};
use hikari_settings_import::{
    Destination, Disposition, MAX_SOURCE_FILE_BYTES, Plan, PlanOptions, PlanRow, ReadBy,
    SourceFile, SourceKind, apply_plan, build_plan, proposed_rows, sha256_hex,
};

const BUILD_HEADER: &str = "[Kainote v0.9.0.1500]\r\n";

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

fn string_list(val: &SettingValue) -> &[String] {
    match val {
        SettingValue::List(items) => items,
        other => panic!("expected SettingValue::List, got {other:?}"),
    }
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
