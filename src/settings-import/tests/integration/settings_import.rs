use std::fs;
use std::path::Path;

use hikari_hotkeys::{HotkeyKey, HotkeyMap, HotkeyWindow, hotkey_id_of, read_hotkey_lines};
use hikari_settings::SettingValue;
use hikari_settings::migrations::{AUDIO_HOTKEYS_SETTING, HOTKEYS_SETTING};
use hikari_settings_import::{
    Destination, Disposition, MAX_SOURCE_FILE_BYTES, Plan, PlanOptions, PlanRow, ReadBy,
    SourceFile, SourceKind, apply_plan, build_plan, proposed_rows, read_aegisub_hotkey_file,
    sha256_hex,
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

fn notes(row: &PlanRow) -> Vec<(&'static str, Vec<&str>)> {
    row.notes
        .iter()
        .map(|note| {
            let name = note.ftl.strip_prefix("settings-import-note-");
            let args = note.args.iter().map(String::as_str).collect();
            (name.unwrap_or(note.ftl), args)
        })
        .collect()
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
    assert_eq!(notes(ass), [("save-as", vec![])]);
    for symbol in [
        "GLOBAL_CONVERT_TO_SRT",
        "GLOBAL_CONVERT_TO_TMP",
        "GLOBAL_CONVERT_TO_MDVD",
        "GLOBAL_CONVERT_TO_MPL2",
    ] {
        let row = row_of(&plan, &format!("shortcut:{symbol}:G"));
        assert_eq!(row.disposition, Disposition::Retired, "{symbol}");
        assert_eq!(notes(row), [("export-as", vec![])]);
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
    assert!(notes(file).contains(&("hotkeys-recovered", vec![])));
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
    assert_eq!(notes(blank), [("blank-keys", vec![])]);
    let undo = row_of(&plan, "shortcut:GLOBAL_UNDO:G");
    assert_eq!(undo.disposition, Disposition::Missing);
    assert!(undo.selectable);
    assert!(!undo.proposed_import);
    assert_eq!(notes(undo), [("default-not-listed", vec!["Ctrl-Z"])]);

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
    assert_eq!(
        notes(row_of(&mixed, "record:Config/Hotkeys.txt:2")),
        [("no-panel-letter", vec![])]
    );
    let invalid = row_of(&mixed, "shortcut:GLOBAL_UNDO:G");
    assert_eq!(invalid.disposition, Disposition::Unresolved);
    assert_eq!(notes(invalid), [("no-such-key", vec!["Bogus"])]);
    assert_eq!(
        row_of(&mixed, "shortcut:GLOBAL_SAVE_SUBS:S").value,
        Some(SettingValue::Text("Ctrl-Alt-W".to_owned()))
    );
}

#[test]
fn aegisub_hotkey_files_of_every_version_give_the_same_bindings() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/aegisub-hotkeys");
    for (version, old_form) in [
        ("3.1.3", true),
        ("3.2.2", false),
        ("3.5", false),
        ("arch1t3cht-3.4.2", false),
    ] {
        let text = fs::read_to_string(folder.join(format!("{version}.json"))).unwrap();
        assert_eq!(read_aegisub_hotkey_file(&text).old_form, old_form);
        let plan = build_plan(
            &[source(SourceKind::AegisubHotkeys, "hotkey.json", text)],
            &linux_host(),
            &read_by(ReadBy::Linux),
        );
        for (id, keys) in [
            ("AUDIO_STOP:A", "H"),
            ("GLOBAL_START_FRAME_EARLIER:A", "Num 4"),
            ("GLOBAL_QUIT:G", "Ctrl-Q"),
            ("GLOBAL_VIDEO_ZOOM_OUT:G", "Ctrl-Num -"),
            ("VIDEO_TOOL_POSITION:V", "S"),
            ("GLOBAL_NEXT_FRAME:S", "Right"),
            ("EDITBOX_CHANGE_COLOR_PRIMARY:E", "Alt-1"),
        ] {
            assert_eq!(
                row_of(&plan, &format!("shortcut:{id}")).value,
                Some(SettingValue::Text(keys.to_owned())),
                "{version} {id}"
            );
        }
        for (id, disposition) in [
            ("Always:audio/stop:KP_8", Disposition::Superseded),
            (
                "Styling Assistant:grid/line/next:PageDown",
                Disposition::Unresolved,
            ),
            (
                "Default:video/focus_seek:Ctrl-Space",
                Disposition::Unresolved,
            ),
        ] {
            let row = row_of(&plan, &format!("aegisub:{id}"));
            assert_eq!(row.disposition, disposition, "{version} {id}");
            assert!(!row.selectable);
        }
    }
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
