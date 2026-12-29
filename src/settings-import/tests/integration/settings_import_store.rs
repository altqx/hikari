use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_settings::migrations::AUDIO_HOTKEYS_SETTING;
use hikari_settings::{Defaults, FileStore, SettingValue, WindowId};
use hikari_settings_import::{
    Disposition, ImportStatus, MAX_SOURCE_FILE_BYTES, Plan, PlanOptions, SettingsBackend,
    SettingsImportController, SettingsImportStore, Snapshot, StoreResult, build_plan,
    proposed_rows,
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
}

type FileImportStore = SettingsImportStore<FileStore>;

struct Session {
    store: FileImportStore,
}

impl Session {
    fn new(folder: &Path) -> Self {
        let settings = FileStore::open(folder, Defaults::default());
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

#[test]
fn a_root_that_cannot_be_read_leaves_nothing_of_the_previous_one_to_import() {
    let folder = TempDir::new();
    let readable = LegacyRoot::new();
    let too_large = LegacyRoot::new();
    fs::File::options()
        .write(true)
        .open(too_large.dir.join("Config/Config.txt"))
        .unwrap()
        .set_len(MAX_SOURCE_FILE_BYTES as u64 + 1)
        .unwrap();
    let store = SettingsImportStore::new(
        FileStore::open(folder.path(), Defaults::default()),
        folder.path(),
        "default",
    );
    let mut importer = SettingsImportController::new(Some(store), Vec::new());
    for broken in [too_large.dir.path().to_owned(), folder.join("gone")] {
        assert!(importer.choose(&readable.dir.path().to_string_lossy()));
        assert!(!importer.chosen().is_empty());

        assert!(!importer.choose(&broken.to_string_lossy()));
        assert_ne!(importer.status(), &ImportStatus::Clear);
        assert_eq!(importer.root(), Some(broken.as_path()));
        assert!(importer.rows().is_empty() && importer.chosen().is_empty());
        assert!(!importer.import_chosen());
    }
}

#[test]
fn an_oversized_dictionary_leaves_the_rest_to_import() {
    let legacy = LegacyRoot::new();
    for name in ["big.dic", "big.aff"] {
        write_file(&legacy.dir.join("Dictionary").join(name), b"1\nword\n");
    }
    fs::File::options()
        .write(true)
        .open(legacy.dir.join("Dictionary/big.dic"))
        .unwrap()
        .set_len(MAX_SOURCE_FILE_BYTES as u64 + 1)
        .unwrap();
    let folder = TempDir::new();
    {
        let s = Session::new(folder.path());
        let r = review(&s.store, legacy.dir.path());
        let big = r.plan.row("file:Dictionary/big.dic").unwrap();
        assert_eq!(big.disposition, Disposition::Unresolved);
        assert_eq!(
            s.store
                .activate(&r.plan, &proposed_rows(&r.plan), &r.snapshot, &r.revision),
            StoreResult::Activated
        );
    }
    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert_eq!(
        next.store.settings().text("grid.font", WindowId(0)),
        "Arial"
    );
    assert_eq!(
        read_file(&folder.join("Dictionary/UserDic.udic")),
        LEGACY_WORDS
    );
    assert!(!folder.join("Dictionary/big.dic").exists());
}

#[test]
fn a_dictionary_that_could_not_be_written_is_written_at_a_later_start() {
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
    let words = folder.join("Dictionary/UserDic.udic");
    fs::create_dir_all(&words).unwrap();
    {
        let mut blocked = Session::new(folder.path());
        assert!(blocked.store.recover());
        assert!(blocked.store.pending());
        let next_review = blocked.store.destination();
        assert_eq!(
            next_review.files["Dictionary/UserDic.udic"].bytes,
            LEGACY_WORDS
        );
        blocked
            .store
            .settings_mut()
            .set("grid.font", SettingValue::Text("Mine".to_owned()))
            .unwrap();
        assert!(!blocked.store.recover());
    }
    fs::remove_dir(&words).unwrap();

    let mut next = Session::new(folder.path());
    assert!(next.store.recover());
    assert_eq!(read_file(&words), LEGACY_WORDS);
    assert_eq!(next.store.settings().text("grid.font", WindowId(0)), "Mine");
    assert!(!next.store.pending());
    assert!(!next.store.recover());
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
    assert_eq!(
        next.store.settings().text("grid.font", WindowId(0)),
        "Arial"
    );
    assert!(next.store.settings().is_set(AUDIO_HOTKEYS_SETTING));
    assert!(
        next.store
            .settings()
            .list(AUDIO_HOTKEYS_SETTING, WindowId(0))
            .is_empty()
    );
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
