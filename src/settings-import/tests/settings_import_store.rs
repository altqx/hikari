use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_hotkeys::{HotkeyMap, hotkey_lines, load_default_hotkeys};
use hikari_settings::migrations::{AUDIO_HOTKEYS_SETTING, HOTKEYS_SETTING};
use hikari_settings::{DefaultValue, FileStorage, SettingValue, Settings, find_setting};
use hikari_settings_import::{
    Disposition, Plan, PlanOptions, SettingsBackend, SettingsImportController, SettingsImportStore,
    Snapshot, Step, StoreResult, build_plan, proposed_rows, sha256_hex,
};
use serde_json::{Map as JsonMap, Value as JsonValue};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const LEGACY_WORDS: &[u8] = b"\xEF\xBB\xBFs\xC5\x82owo\r\n";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-si-store-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn read_file(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_default()
}

fn config_text(extra: &str) -> Vec<u8> {
    let mut out = String::from("[HikariSub v0.0.1-rc.1]\r\n");
    for i in 1..=11 {
        out.push_str(&format!("EDITBOX_TAG_BUTTON_VALUE{i}=\r\n"));
    }
    out.push_str(extra);
    out.into_bytes()
}

fn file_url(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

struct LegacyRoot {
    dir: TempDir,
}

impl LegacyRoot {
    fn new() -> Self {
        let dir = TempDir::new();
        write_file(
            &dir.join("Config/Config.txt"),
            &config_text(
                "GRID_FONT=Arial\r\nGRID_FONT_SIZE=12\r\nPROGRAM_THEME=Mine\r\nTOOLBAR_ALIGNMENT=1\r\nSUBS_RECENT_FILES={\r\n\tD:\\media\\a.ass\r\n}\r\n",
            ),
        );
        write_file(
            &dir.join("Config/Hotkeys.txt"),
            b"[Kainote v0.9.0.1500]\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nGLOBAL_VIDEO_INDEXING G=Ctrl-Alt-I\r\nNOT_AN_ACTION G=Ctrl-K\r\n",
        );
        write_file(
            &dir.join("Config/Rules.txt"),
            b"#HikariSub rules file\r\n1\r\nTypo\x0Cteh\x0Cthe\x0C0\r\n",
        );
        write_file(&dir.join("Dictionary/UserDic.udic"), LEGACY_WORDS);
        write_file(
            &dir.join("Themes/Mine.txt"),
            b"WINDOW_BACKGROUND=#000000\r\n",
        );
        Self { dir }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    fn bytes(&self) -> BTreeMap<&'static str, Vec<u8>> {
        let mut out = BTreeMap::new();
        for p in [
            "Config/Config.txt",
            "Config/Hotkeys.txt",
            "Config/Rules.txt",
            "Dictionary/UserDic.udic",
            "Themes/Mine.txt",
        ] {
            out.insert(p, read_file(&self.path(p)));
        }
        out
    }
}

type FileImportStore = SettingsImportStore<Settings<FileStorage>>;

struct Session {
    store: FileImportStore,
}

impl Session {
    fn new(folder: &Path) -> Self {
        let settings = Settings::new(FileStorage::open(folder));
        let store = SettingsImportStore::new(settings, folder, "default");
        Self { store }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.store.settings_mut().sync();
    }
}

struct Review {
    snapshot: Snapshot,
    plan: Plan,
    revision: String,
}

fn review(store: &FileImportStore, root_path: &Path) -> Review {
    let root = FileImportStore::inspect_root(root_path).expect("valid root");
    let snapshot = store.snapshot(&root).expect("snapshot");
    let previous = store.active_receipt();
    let opts = PlanOptions {
        previous: previous.as_ref(),
        theme_files: snapshot.theme_files.clone(),
        ..PlanOptions::default()
    };
    let revision = store.revision();
    let dest = store.destination();
    let plan = build_plan(&snapshot.sources, &dest, &opts);
    Review {
        snapshot,
        plan,
        revision,
    }
}

fn add_rules_toml_to_generations(folder: &Path, bytes: &[u8]) -> usize {
    let generations = folder.join("Import/generations");
    let mut added = 0usize;
    for entry in fs::read_dir(&generations).unwrap().flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let profile_path = dir.join("profile.json");
        let mut obj: JsonMap<String, JsonValue> =
            serde_json::from_slice(&read_file(&profile_path)).unwrap();
        for part in ["profile", "base"] {
            let key = format!("{part}Files");
            let mut files = obj
                .get(&key)
                .and_then(JsonValue::as_array)
                .cloned()
                .unwrap_or_default();
            files.push(JsonValue::String("rules.toml".to_owned()));
            obj.insert(key, JsonValue::Array(files));
            write_file(&dir.join(part).join("rules.toml"), bytes);
            added += 1;
        }
        write_file(
            &profile_path,
            &serde_json::to_vec_pretty(&JsonValue::Object(obj)).unwrap(),
        );
    }
    added
}

fn generation_names(import_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(import_dir.join("generations"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(ToOwned::to_owned))
        .collect();
    names.sort();
    names
}

// parity: SettingsImportTests::seededDictionaryCopiesStayOutOfTheProfileUntilChanged
#[test]
fn seeded_dictionary_copies_stay_out_of_the_profile_until_changed() {
    let dir = TempDir::new();
    let folder = dir.join("user");
    let dictionaries = folder.join("dictionaries");
    let bundled = dir.join("program/Dictionary");
    fs::create_dir_all(&dictionaries).unwrap();
    fs::create_dir_all(&bundled).unwrap();
    write_file(&bundled.join("en_US.dic"), b"1\nword\n");
    write_file(&dictionaries.join("en_US.dic"), b"1\nword\n");
    write_file(&dictionaries.join("UserDic.udic"), b"mine\n");

    let mut store = SettingsImportStore::new(
        Settings::new(FileStorage::open(&folder)),
        &folder,
        "default",
    );
    store.set_dictionary_folder(&dictionaries, Some(bundled));
    let files = store.live_profile().files;
    assert!(files.contains_key("Dictionary/UserDic.udic"));
    assert!(!files.contains_key("Dictionary/en_US.dic"));

    write_file(&dictionaries.join("en_US.dic"), b"2\nword\nmine\n");
    let files = store.live_profile().files;
    assert_eq!(
        files.get("Dictionary/en_US.dic").map(Vec::as_slice),
        Some(b"2\nword\nmine\n".as_slice())
    );
}

// parity: SettingsImportTests::rootsAreListedNeverCombined
#[test]
fn roots_are_listed_never_combined() {
    let a = LegacyRoot::new();
    let b = LegacyRoot::new();
    let empty = TempDir::new();
    let roots = FileImportStore::discover_roots(&[
        empty.path().to_path_buf(),
        a.dir.path().to_path_buf(),
        b.dir.path().to_path_buf(),
        a.dir.path().join("."),
        PathBuf::new(),
    ]);
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].path, a.dir.path());
    assert_eq!(roots[1].path, b.dir.path());
    assert_eq!(
        roots[0].files,
        vec![
            "Config/Config.txt",
            "Config/Hotkeys.txt",
            "Config/Rules.txt",
            "Dictionary/UserDic.udic",
        ]
    );
    assert_eq!(roots[0].themes, vec!["Themes/Mine.txt"]);
    assert!(FileImportStore::inspect_root(empty.path()).is_none());
}

// parity: SettingsImportTests::dictionariesAloneAreNoLegacyRoot
#[test]
fn dictionaries_alone_are_no_legacy_root() {
    let program = TempDir::new();
    write_file(&program.join("Dictionary/en_US.dic"), b"1\nword\n");
    write_file(&program.join("Dictionary/en_US.aff"), b"1\nword\n");
    assert!(FileImportStore::inspect_root(program.path()).is_none());
    assert!(FileImportStore::discover_roots(&[program.path().to_path_buf()]).is_empty());
}

// parity: SettingsImportTests::snapshotKeepsTheBytesAndTheirHashes
#[test]
fn snapshot_keeps_the_bytes_and_their_hashes() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let s = Session::new(folder.path());
    let before = legacy.bytes();
    let root = FileImportStore::inspect_root(legacy.dir.path()).unwrap();
    let snap = s.store.snapshot(&root).unwrap();
    assert_eq!(snap.sources.len(), 4);
    for src in &snap.sources {
        let copied = read_file(&snap.dir.join(&src.path));
        assert_eq!(copied, before[src.path.as_str()]);
        assert_eq!(src.sha256, sha256_hex(&before[src.path.as_str()]));
    }
    let json: JsonValue =
        serde_json::from_slice(&read_file(&snap.dir.join("snapshot.json"))).unwrap();
    let files = json["files"].as_array().unwrap();
    assert_eq!(files.len(), 4);
    assert_eq!(files[0]["header"], "[HikariSub v0.0.1-rc.1]");
    assert_eq!(files[3]["encoding"], "UTF-8");
    assert_eq!(files[3]["bom"], true);
    assert_eq!(s.store.snapshot(&root).unwrap().dir, snap.dir);
    assert!(FileImportStore::sources_unchanged(&snap));
    assert_eq!(legacy.bytes(), before);
}

// parity: SettingsImportTests::importTakesEffectAtTheNextStart
#[test]
fn import_takes_effect_at_the_next_start() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let before = legacy.bytes();
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            r.plan.row("setting:grid.font").unwrap().disposition,
            Disposition::Change
        );
        assert_eq!(
            r.plan.row("setting:TOOLBAR_ALIGNMENT").unwrap().disposition,
            Disposition::Retired
        );
        assert_eq!(
            r.plan
                .row("shortcut:GLOBAL_VIDEO_INDEXING:G")
                .unwrap()
                .disposition,
            Disposition::Retired
        );
        assert_eq!(
            r.plan
                .row("record:Config/Hotkeys.txt:4")
                .unwrap()
                .disposition,
            Disposition::Unresolved
        );
        assert_eq!(
            r.plan.row("file:Themes/Mine.txt").unwrap().disposition,
            Disposition::Excluded
        );
        assert_eq!(
            r.plan.row("file:Config/Rules.txt").unwrap().disposition,
            Disposition::Retired
        );
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
        assert!(s.store.pending());
        assert!(!s.store.settings().is_set("grid.font"));
        assert!(!folder.join("Dictionary/UserDic.udic").exists());
        assert_eq!(
            s.store.destination().values["grid.font"],
            SettingValue::Text("Arial".to_owned())
        );
    }
    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert!(!next.store.pending());
    assert_eq!(next.store.settings().text("grid.font"), "Arial");
    assert_eq!(next.store.settings().integer("grid.fontSize"), 12);
    assert!(!next.store.settings().is_set("program.theme"));
    assert!(!next.store.settings().is_set("toolbar.alignment"));
    assert_eq!(
        next.store.settings().list("recent.subtitles"),
        vec!["D:\\media\\a.ass"]
    );
    assert!(
        next.store
            .settings()
            .list(HOTKEYS_SETTING)
            .contains(&"GLOBAL_SAVE_SUBS G=Ctrl-Alt-S".to_owned())
    );
    next.store.settings_mut().sync();
    let settings_toml = String::from_utf8(read_file(&folder.join("settings.toml"))).unwrap();
    assert!(
        settings_toml.contains("font = \"Arial\"") && settings_toml.contains("fontSize = 12"),
        "{settings_toml}"
    );
    let hotkeys_toml = String::from_utf8(read_file(&folder.join("hotkeys.toml"))).unwrap();
    assert!(
        hotkeys_toml.contains("GLOBAL_SAVE_SUBS = \"Ctrl-Alt-S\""),
        "{hotkeys_toml}"
    );
    let state: JsonValue = serde_json::from_slice(&read_file(&folder.join("state.json"))).unwrap();
    assert_eq!(state["recent"]["subtitles"].as_array().unwrap().len(), 1);
    assert!(!folder.join("hikari.ini").exists());
    assert!(!folder.join("rules.toml").exists());
    assert_eq!(
        read_file(&folder.join("Dictionary/UserDic.udic")),
        LEGACY_WORDS
    );
    assert!(!next.store.recover());
    let expected_root = legacy.dir.path().to_string_lossy().replace('\\', "/");
    assert_eq!(next.store.active_receipt().unwrap().root, expected_root);
    assert_eq!(legacy.bytes(), before);
}

// parity: SettingsImportTests::aDefaultInTheStagedBaseIsNotAnEdit
#[test]
fn a_default_in_the_staged_base_is_not_an_edit() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let import_dir;
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
        assert!(!s.store.settings().is_set("grid.font"));
        import_dir = s.store.import_dir();
    }
    let staged = generation_names(&import_dir)
        .into_iter()
        .filter_map(|n| n.parse::<i32>().ok())
        .max()
        .unwrap();
    let profile_path = import_dir
        .join("generations")
        .join(staged.to_string())
        .join("profile.json");
    let mut obj: JsonMap<String, JsonValue> =
        serde_json::from_slice(&read_file(&profile_path)).unwrap();
    let mut base = obj
        .get("baseValues")
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    let font_default = match find_setting("grid.font").unwrap().default {
        DefaultValue::Text(s) => s,
        _ => unreachable!(),
    };
    let mut font_val = JsonMap::new();
    font_val.insert(
        "string".to_owned(),
        JsonValue::String(font_default.to_owned()),
    );
    base.insert("grid.font".to_owned(), JsonValue::Object(font_val));

    let mut defaults = HotkeyMap::new();
    load_default_hotkeys(&mut defaults, false);
    let lines: Vec<JsonValue> = hotkey_lines(&defaults, false)
        .into_iter()
        .map(JsonValue::String)
        .collect();
    let mut hotkeys_val = JsonMap::new();
    hotkeys_val.insert("list".to_owned(), JsonValue::Array(lines));
    base.insert(HOTKEYS_SETTING.to_owned(), JsonValue::Object(hotkeys_val));
    obj.insert("baseValues".to_owned(), JsonValue::Object(base));
    write_file(
        &profile_path,
        &serde_json::to_vec_pretty(&JsonValue::Object(obj)).unwrap(),
    );

    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert_eq!(next.store.settings().text("grid.font"), "Arial");
    assert!(
        next.store
            .settings()
            .list(HOTKEYS_SETTING)
            .contains(&"GLOBAL_SAVE_SUBS G=Ctrl-Alt-S".to_owned())
    );
}

#[test]
fn no_audio_shortcuts_stay_through_an_import() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    {
        let mut s = Session::new(folder.path());
        s.store
            .settings_mut()
            .set(AUDIO_HOTKEYS_SETTING, SettingValue::List(Vec::new()))
            .unwrap();
        assert!(s.store.settings().is_set(AUDIO_HOTKEYS_SETTING));
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
    }
    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert_eq!(next.store.settings().text("grid.font"), "Arial");
    assert!(next.store.settings().is_set(AUDIO_HOTKEYS_SETTING));
    assert!(next.store.settings().list(AUDIO_HOTKEYS_SETTING).is_empty());
}

// parity: SettingsImportTests::repeatedImportIsANoOp
#[test]
fn repeated_import_is_a_no_op() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
    }
    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    let active = next.store.active_generation();
    let generations = generation_names(&next.store.import_dir());
    let again = review(&next.store, legacy.dir.path());
    assert!(proposed_rows(&again.plan).is_empty());
    assert_eq!(
        next.store.activate(
            &again.plan,
            &proposed_rows(&again.plan),
            &again.snapshot,
            &again.revision,
        ),
        StoreResult::NoChange
    );
    assert_eq!(next.store.active_generation(), active);
    assert_eq!(generation_names(&next.store.import_dir()), generations);
    assert_eq!(next.store.settings().list("recent.subtitles").len(), 1);
}

// parity: SettingsImportTests::interruptedActivationKeepsThePreviousGeneration
#[test]
fn interrupted_activation_keeps_the_previous_generation() {
    for step in [
        Step::Backup,
        Step::Files,
        Step::Profile,
        Step::Complete,
        Step::Manifest,
    ] {
        let legacy = LegacyRoot::new();
        let folder = TempDir::new();
        {
            let mut s = Session::new(folder.path());
            s.store
                .settings_mut()
                .set("grid.font", SettingValue::Text("Mine".to_owned()))
                .unwrap();
            let r = review(&s.store, legacy.dir.path());
            let mut chosen = proposed_rows(&r.plan);
            chosen.insert("setting:grid.font".to_owned());
            s.store.fail_at = Some(Box::new(move |at| at == step));
            assert_eq!(
                s.store.activate(&r.plan, &chosen, &r.snapshot, &r.revision),
                StoreResult::StagingFailed,
                "{step:?}"
            );
            assert_eq!(s.store.active_generation(), 0, "{step:?}");
            assert!(!s.store.pending(), "{step:?}");
            if step != Step::Backup && step != Step::Manifest {
                assert!(!s.store.incomplete_staging().is_empty(), "{step:?}");
            }
        }
        {
            let mut next = Session::new(folder.path());
            assert!(!next.store.recover(), "{step:?}");
            assert_eq!(next.store.settings().text("grid.font"), "Mine", "{step:?}");
            assert!(!next.store.settings().is_set("grid.fontSize"), "{step:?}");
            assert!(!folder.join("Dictionary/UserDic.udic").exists(), "{step:?}");
            let r = review(&next.store, legacy.dir.path());
            assert_eq!(
                next.store
                    .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
                StoreResult::Activated,
                "{step:?}"
            );
        }
        let mut last = Session::new(folder.path());
        assert!(last.store.recover(), "{step:?}");
        assert_eq!(last.store.settings().text("grid.font"), "Mine", "{step:?}");
        assert_eq!(
            last.store.settings().integer("grid.fontSize"),
            12,
            "{step:?}"
        );
    }
}

// parity: SettingsImportTests::interruptedStartFinishesTheActivation
#[test]
fn interrupted_start_finishes_the_activation() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
    }
    let ini;
    {
        let mut s = Session::new(folder.path());
        assert!(s.store.recover());
        s.store.settings_mut().sync();
        ini = read_file(&folder.join("settings.toml"));
        fs::remove_file(s.store.import_dir().join("live")).unwrap();
    }
    let mut again = Session::new(folder.path());
    assert!(again.store.pending());
    assert!(again.store.recover());
    again.store.settings_mut().sync();
    assert_eq!(read_file(&folder.join("settings.toml")), ini);
    assert_eq!(again.store.settings().text("grid.font"), "Arial");
}

// parity: SettingsImportTests::editsAfterStagingAreKept
#[test]
fn edits_after_staging_are_kept() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    {
        let mut s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert!(r.plan.row("setting:grid.font").unwrap().proposed_import);
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
        assert!(s.store.edits_kept_over_import().is_empty());
        s.store
            .settings_mut()
            .set("grid.hideColumns", SettingValue::Int(6))
            .unwrap();
        s.store
            .settings_mut()
            .set("grid.font", SettingValue::Text("Later".to_owned()))
            .unwrap();
        write_file(&folder.join("Dictionary/UserDic.udic"), b"mine\r\n");
        assert_eq!(
            s.store.edits_kept_over_import(),
            vec!["grid.font", "Dictionary/UserDic.udic"]
        );
        assert_eq!(
            s.store.destination().values["grid.font"],
            SettingValue::Text("Later".to_owned())
        );
    }
    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert_eq!(next.store.settings().integer("grid.hideColumns"), 6);
    assert_eq!(next.store.settings().text("grid.font"), "Later");
    assert_eq!(
        read_file(&folder.join("Dictionary/UserDic.udic")),
        b"mine\r\n"
    );
    assert_eq!(next.store.settings().integer("grid.fontSize"), 12);
    assert!(next.store.edits_kept_over_import().is_empty());
    assert_eq!(
        next.store.edits_since_activation(),
        vec!["grid.font", "grid.hideColumns", "Dictionary/UserDic.udic"]
    );
}

// parity: SettingsImportTests::importsWaitingTogetherBothTakeEffect
#[test]
fn imports_waiting_together_both_take_effect() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let first;
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        let mut chosen = proposed_rows(&r.plan);
        assert!(chosen.remove("setting:grid.fontSize"));
        assert_eq!(
            s.store.activate(&r.plan, &chosen, &r.snapshot, &r.revision),
            StoreResult::Activated
        );
        first = s.store.active_generation();
        let again = review(&s.store, legacy.dir.path());
        let mut chosen = proposed_rows(&again.plan);
        chosen.insert("setting:grid.fontSize".to_owned());
        assert_eq!(
            s.store
                .activate(&again.plan, &chosen, &again.snapshot, &again.revision),
            StoreResult::Activated
        );
        assert_eq!(s.store.previous_generation(), first);
    }
    {
        let mut next = Session::new(folder.path());
        assert!(next.store.recover());
        assert_eq!(next.store.settings().text("grid.font"), "Arial");
        assert_eq!(next.store.settings().integer("grid.fontSize"), 12);
        assert_eq!(
            read_file(&folder.join("Dictionary/UserDic.udic")),
            LEGACY_WORDS
        );
        assert!(
            next.store
                .settings()
                .list(HOTKEYS_SETTING)
                .contains(&"GLOBAL_SAVE_SUBS G=Ctrl-Alt-S".to_owned())
        );
        assert_eq!(next.store.rollback(), StoreResult::Activated);
    }
    let mut back = Session::new(folder.path());
    assert!(back.store.recover());
    assert_eq!(back.store.active_generation(), first);
    assert_eq!(back.store.settings().text("grid.font"), "Arial");
    assert!(!back.store.settings().is_set("grid.fontSize"));
    assert!(folder.join("Dictionary/UserDic.udic").exists());
}

// parity: SettingsImportTests::interruptedActivationKeepsTheActiveImport
#[test]
fn interrupted_activation_keeps_the_active_import() {
    for waiting in [false, true] {
        for step in [
            Step::Backup,
            Step::Files,
            Step::Profile,
            Step::Complete,
            Step::Manifest,
        ] {
            let legacy = LegacyRoot::new();
            let folder = TempDir::new();
            let first;
            let previous;
            let import_again = |s: &mut Session, first: i32, previous: i32| {
                s.store
                    .settings_mut()
                    .set("grid.hideColumns", SettingValue::Int(4))
                    .unwrap();
                let r = review(&s.store, legacy.dir.path());
                let mut chosen = proposed_rows(&r.plan);
                chosen.insert("setting:grid.fontSize".to_owned());
                s.store.fail_at = Some(Box::new(move |at| at == step));
                assert_eq!(
                    s.store.activate(&r.plan, &chosen, &r.snapshot, &r.revision),
                    StoreResult::StagingFailed,
                    "{step:?} waiting={waiting}"
                );
                assert_eq!(s.store.active_generation(), first);
                assert_eq!(s.store.previous_generation(), previous);
                assert_eq!(s.store.pending(), waiting);
                if step != Step::Backup && step != Step::Manifest {
                    assert!(!s.store.incomplete_staging().is_empty());
                }
            };
            {
                let mut s = Session::new(folder.path());
                s.store
                    .settings_mut()
                    .set("grid.font", SettingValue::Text("Mine".to_owned()))
                    .unwrap();
                let r = review(&s.store, legacy.dir.path());
                let mut chosen = proposed_rows(&r.plan);
                assert!(chosen.remove("setting:grid.fontSize"));
                assert_eq!(
                    s.store.activate(&r.plan, &chosen, &r.snapshot, &r.revision),
                    StoreResult::Activated
                );
                first = s.store.active_generation();
                previous = s.store.previous_generation();
                assert!(first > 0 && previous > 0);
                if waiting {
                    import_again(&mut s, first, previous);
                }
            }
            if !waiting {
                let mut s = Session::new(folder.path());
                assert!(s.store.recover());
                import_again(&mut s, first, previous);
            }
            {
                let mut next = Session::new(folder.path());
                assert_eq!(next.store.recover(), waiting);
                assert_eq!(next.store.active_generation(), first);
                assert_eq!(next.store.previous_generation(), previous);
                assert_eq!(next.store.settings().text("grid.font"), "Mine");
                assert_eq!(
                    read_file(&folder.join("Dictionary/UserDic.udic")),
                    LEGACY_WORDS
                );
                assert_eq!(next.store.settings().integer("grid.hideColumns"), 4);
                assert!(!next.store.settings().is_set("grid.fontSize"));
                assert_eq!(next.store.rollback(), StoreResult::Activated);
            }
            let mut back = Session::new(folder.path());
            assert!(back.store.recover());
            assert_eq!(back.store.active_generation(), previous);
            assert_eq!(back.store.settings().text("grid.font"), "Mine");
            assert!(!back.store.settings().is_set("grid.hideColumns"));
            assert!(!folder.join("Dictionary/UserDic.udic").exists());
        }
    }
}

// parity: SettingsImportTests::rollbackRestoresThePreviousGeneration
#[test]
fn rollback_restores_the_previous_generation() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let before = legacy.bytes();
    {
        let mut s = Session::new(folder.path());
        s.store
            .settings_mut()
            .set("grid.font", SettingValue::Text("Mine".to_owned()))
            .unwrap();
        s.store
            .settings_mut()
            .set("grid.hideColumns", SettingValue::Int(3))
            .unwrap();
        let r = review(&s.store, legacy.dir.path());
        let mut chosen = proposed_rows(&r.plan);
        chosen.insert("setting:grid.font".to_owned());
        assert_eq!(
            s.store.activate(&r.plan, &chosen, &r.snapshot, &r.revision),
            StoreResult::Activated
        );
        assert!(s.store.can_roll_back());
    }
    {
        let mut s = Session::new(folder.path());
        assert!(s.store.recover());
        assert_eq!(s.store.settings().text("grid.font"), "Arial");
        s.store
            .settings_mut()
            .set("grid.fontSize", SettingValue::Int(20))
            .unwrap();
        write_file(&folder.join("Dictionary/UserDic.udic"), b"inne\r\n");
        let edits = s.store.edits_since_activation();
        assert_eq!(edits, vec!["grid.fontSize", "Dictionary/UserDic.udic"]);
        assert_eq!(s.store.rollback(), StoreResult::Activated);
        assert!(s.store.pending());
    }
    let mut back = Session::new(folder.path());
    assert!(back.store.recover());
    assert_eq!(back.store.settings().text("grid.font"), "Mine");
    assert_eq!(back.store.settings().integer("grid.hideColumns"), 3);
    assert!(!back.store.settings().is_set("grid.fontSize"));
    assert!(!back.store.settings().is_set("recent.subtitles"));
    assert!(!back.store.settings().is_set(HOTKEYS_SETTING));
    assert!(!folder.join("Dictionary/UserDic.udic").exists());
    assert!(!back.store.can_roll_back());
    assert_eq!(back.store.rollback(), StoreResult::NothingToRollBack);
    assert_eq!(legacy.bytes(), before);
    let again = review(&back.store, legacy.dir.path());
    assert!(
        again
            .plan
            .row("setting:grid.fontSize")
            .unwrap()
            .proposed_import
    );
}

// parity: SettingsImportTests::importedRulesFromBeforeTheRemovalNeverTouchRulesToml
#[test]
fn imported_rules_from_before_the_removal_never_touch_rules_toml() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let mine = b"version = 1\n\n[[rule]]\nfind = \"mine\"\n";
    write_file(&folder.join("rules.toml"), mine);
    for font_size in ["GRID_FONT_SIZE=12\r\n", "GRID_FONT_SIZE=14\r\n"] {
        write_file(&legacy.path("Config/Config.txt"), &config_text(font_size));
        {
            let s = Session::new(folder.path());
            let r = review(&s.store, legacy.dir.path());
            assert_eq!(
                s.store
                    .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
                StoreResult::Activated
            );
        }
        let mut s = Session::new(folder.path());
        assert!(s.store.recover());
    }
    assert!(add_rules_toml_to_generations(folder.path(), b"imported\n") >= 4);
    {
        let s = Session::new(folder.path());
        assert!(s.store.edits_since_activation().is_empty());
        assert_eq!(s.store.rollback(), StoreResult::Activated);
    }
    let mut back = Session::new(folder.path());
    assert!(back.store.recover());
    assert_eq!(read_file(&folder.join("rules.toml")), mine);
    assert!(!folder.join("Rules.txt").exists());
}

// parity: SettingsImportTests::staleSourcesAndDestinationsAreRefused
#[test]
fn stale_sources_and_destinations_are_refused() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let mut s = Session::new(folder.path());
    let r = review(&s.store, legacy.dir.path());
    s.store
        .settings_mut()
        .set("grid.hideColumns", SettingValue::Int(2))
        .unwrap();
    assert_eq!(
        s.store
            .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
        StoreResult::StaleDestination
    );
    let fresh = review(&s.store, legacy.dir.path());
    write_file(
        &legacy.path("Config/Hotkeys.txt"),
        b"[Kainote v0.9.0.1500]\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-Q\r\n",
    );
    assert_eq!(
        s.store.activate(
            &fresh.plan,
            &proposed_rows(&fresh.plan),
            &fresh.snapshot,
            &fresh.revision,
        ),
        StoreResult::StaleSources
    );
    assert_eq!(s.store.active_generation(), 0);
}

// parity: SettingsImportTests::controllerReviewsImportsAndRollsBack
#[test]
fn controller_reviews_imports_and_rolls_back() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let store = SettingsImportStore::new(
        Settings::new(FileStorage::open(folder.path())),
        folder.path(),
        "default",
    );
    let mut c = SettingsImportController::new(Some(store), Vec::new());
    assert!(c.available());
    c.discover(&[legacy.dir.path().to_path_buf()]);
    assert_eq!(c.roots().len(), 1);
    assert!(!c.add_root(&folder.join("none").to_string_lossy()));
    assert!(c.status().contains("holds no legacy settings"));
    assert!(c.add_root(&file_url(legacy.dir.path())));
    assert_eq!(c.roots().len(), 1);
    let first_path = c.roots()[0].path.clone();
    assert!(c.choose(&first_path));
    assert!(c.signals().plan_changed > 0);

    let font = c
        .rows()
        .into_iter()
        .find(|row| row.id == "setting:grid.font")
        .unwrap();
    assert_eq!(font.value, "Arial");
    assert_eq!(font.current, "Tahoma");
    assert_eq!(font.disposition, "change");
    assert!(c.chosen_ids().contains(&"setting:grid.font".to_owned()));

    let plans = c.signals().plan_changed;
    let chosen_before = c.signals().chosen_changed;
    let proposed = c.chosen_ids().len();
    c.set_chosen("setting:grid.font", false);
    assert!(!c.chosen().contains("setting:grid.font"));
    assert!(!c.chosen_ids().contains(&"setting:grid.font".to_owned()));
    assert_eq!(c.signals().chosen_changed, chosen_before + 1);
    c.set_chosen("setting:grid.font", false);
    assert_eq!(c.signals().chosen_changed, chosen_before + 1);
    c.set_chosen("setting:PROGRAM_THEME", true);
    assert!(!c.chosen().contains("setting:PROGRAM_THEME"));
    assert_eq!(c.signals().chosen_changed, chosen_before + 1);

    c.choose_all("proposed", true);
    assert_eq!(c.chosen_ids().len(), proposed);
    c.set_chosen("setting:grid.font", false);
    assert_eq!(c.signals().plan_changed, plans);

    let excluded: Vec<String> = c
        .rows()
        .into_iter()
        .filter(|row| row.disposition == "excluded")
        .map(|row| row.id)
        .collect();
    assert_eq!(
        excluded,
        vec!["setting:PROGRAM_THEME", "file:Themes/Mine.txt"]
    );
    assert!(
        c.summary()
            .starts_with(&format!("{} to import of ", proposed - 1)),
        "{}",
        c.summary()
    );
    assert!(c.summary().contains(", 2 excluded, "), "{}", c.summary());

    assert!(c.import_chosen());
    assert!(c.pending());
    assert!(c.status().contains("starts again"));
    assert!(c.can_roll_back());
    assert!(c.rollback());
    assert!(c.status().contains("before the import"));
}

#[test]
fn tampered_generation_path_traversal_is_rejected() {
    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    let import_dir;
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
        import_dir = s.store.import_dir();
    }
    let staged = generation_names(&import_dir)
        .into_iter()
        .filter_map(|n| n.parse::<i32>().ok())
        .max()
        .unwrap();
    let gen_dir = import_dir.join("generations").join(staged.to_string());
    let profile_path = gen_dir.join("profile.json");
    let mut obj: JsonMap<String, JsonValue> =
        serde_json::from_slice(&read_file(&profile_path)).unwrap();
    obj.insert(
        "profileFiles".to_owned(),
        JsonValue::Array(vec![JsonValue::String("../escape.dic".to_owned())]),
    );
    write_file(
        &profile_path,
        &serde_json::to_vec_pretty(&JsonValue::Object(obj)).unwrap(),
    );

    let mut next = Session::new(folder.path());
    assert!(!next.store.recover());
    assert!(!folder.join("escape.dic").exists());
    let _ = BTreeSet::<String>::new();
}

#[cfg(unix)]
#[test]
fn symlink_source_and_destination_files_are_refused() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new();
    write_file(&outside.join("secret.txt"), b"top-secret");

    let linked_root = TempDir::new();
    fs::create_dir_all(linked_root.join("Config")).unwrap();
    symlink(
        outside.join("secret.txt"),
        linked_root.join("Config/Config.txt"),
    )
    .unwrap();
    assert!(FileImportStore::inspect_root(linked_root.path()).is_none());

    let legacy = LegacyRoot::new();
    let folder = TempDir::new();
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
    }
    fs::create_dir_all(folder.join("Dictionary")).unwrap();
    symlink(
        outside.join("secret.txt"),
        folder.join("Dictionary/UserDic.udic"),
    )
    .unwrap();
    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert_eq!(read_file(&outside.join("secret.txt")), b"top-secret");
}
