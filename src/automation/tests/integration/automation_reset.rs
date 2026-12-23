#![forbid(unsafe_code)]

use hikari_automation::{
    AUTOMATION_RESET_VERSION, AutomationResetOutcome, ResetDate, automation_reset_due,
    native_scripts, recommended_script_specs, reinstall_plan, reset_automation_folder,
};
use hikari_hotkeys::{hotkey_id_of, hotkey_symbol};
use hikari_settings::{OldAppFolders, UserFolder};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const TODAY: ResetDate = ResetDate::new(2026, 11, 12);

static DIR_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-auto-reset-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn root(&self) -> PathBuf {
        self.path.join("user")
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root().join(rel)
    }

    fn backup(&self, suffix: &str) -> PathBuf {
        self.at(&format!("automation-backup-2026-11-12{suffix}"))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write file");
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_default()
}

fn sha256_hex(content: &[u8]) -> String {
    let digest = Sha256::digest(content);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn is_dir_empty(path: &Path) -> bool {
    fs::read_dir(path)
        .map(|mut rd| rd.next().is_none())
        .unwrap_or(false)
}

fn fill_user_folder(dir: &TempDir) {
    write_file(&dir.at("automation/autoload/mine.lua"), b"-- mine");
    write_file(&dir.at("automation/include/lib.lua"), b"-- lib");
    write_file(&dir.at("automation/notes.txt"), b"notes");
    write_file(&dir.at("config/l0.DependencyControl.json"), b"{}");
    write_file(&dir.at("settings.toml"), b"[automation]\n");
    write_file(&dir.at(".bundled-files"), b"0 *\n");
}

#[cfg(unix)]
fn can_deny_writes() -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self")
        .map(|m| m.uid() != 0)
        .unwrap_or(false)
}

#[test]
fn the_gate_is_the_templater_release() {
    assert!(!automation_reset_due(false, "0.1.0-beta.4"));
    assert!(!automation_reset_due(true, "0.1.0-beta.3"));
    assert!(automation_reset_due(true, AUTOMATION_RESET_VERSION));
    assert!(automation_reset_due(true, "0.1.0-beta.10"));
    assert!(automation_reset_due(true, "0.1.0"));
    assert!(!automation_reset_due(true, "not a version"));
}

#[test]
fn the_first_run_moves_everything_and_records_it() {
    let dir = TempDir::new("first");
    fs::create_dir_all(dir.root()).unwrap();
    fill_user_folder(&dir);

    let report = reset_automation_folder(&dir.root(), TODAY);
    assert_eq!(report.outcome, AutomationResetOutcome::Moved);
    assert_eq!(report.backup, dir.backup(""));
    assert_eq!(
        report.moved,
        vec![
            "automation/autoload",
            "automation/include",
            "automation/notes.txt",
            "config",
        ]
    );
    assert_eq!(
        read_bytes(&dir.backup("/automation/autoload/mine.lua")),
        b"-- mine"
    );
    assert_eq!(
        read_bytes(&dir.backup("/automation/include/lib.lua")),
        b"-- lib"
    );
    assert_eq!(read_bytes(&dir.backup("/automation/notes.txt")), b"notes");
    assert_eq!(
        read_bytes(&dir.backup("/config/l0.DependencyControl.json")),
        b"{}"
    );
    assert!(dir.at("automation").is_dir());
    assert!(is_dir_empty(&dir.at("automation")));
    assert!(!dir.at("config").exists());
    assert_eq!(read_bytes(&dir.at("settings.toml")), b"[automation]\n");
    assert!(dir.at(".automation-reset").exists());
}

#[test]
fn upgrading_from_an_old_beta_keeps_every_file_of_the_user() {
    let dir = TempDir::new("upgrade");
    let old = dir.path.join("old");
    let mut record = String::from("0 *\n");
    for (rel, bundled, now) in [
        ("automation/autoload/kara-templater.lua", "old", "old"),
        ("automation/autoload/changed.lua", "old", "mine"),
        ("dictionaries/en_US.dic", "old", "old"),
        ("dictionaries/de_DE.dic", "old", "mine"),
    ] {
        write_file(&old.join(rel), now.as_bytes());
        record.push_str(&format!("{} {rel}\n", sha256_hex(bundled.as_bytes())));
    }
    write_file(&old.join("automation/autoload/own.lua"), b"own");
    write_file(&old.join(".bundled-files"), record.as_bytes());

    let program = dir.path.join("program");
    let mut listing = String::new();
    for rel in [
        "Automation/automation/Autoload/changed.lua",
        "Dictionary/en_US.dic",
        "Dictionary/de_DE.dic",
    ] {
        write_file(&program.join(rel), b"new");
        listing.push_str(&format!("{} {rel}\n", sha256_hex(b"new")));
    }
    write_file(&program.join("bundled-files.sha256"), listing.as_bytes());

    let folder = UserFolder::new(dir.root(), dir.path.join("cache"));
    let earlier = OldAppFolders {
        data: Some(old),
        ..Default::default()
    };
    assert!(folder.move_in(&earlier, false).any_moved);
    let reset = reset_automation_folder(folder.root(), TODAY);
    let seeded = folder
        .seed_automation(&program)
        .and(folder.seed_dictionaries(&program));

    assert_eq!(reset.outcome, AutomationResetOutcome::Moved);
    assert!(seeded.failed.is_empty());
    let backup = |rel: &str| read_bytes(&dir.backup(&format!("/automation/autoload/{rel}")));
    assert_eq!(backup("own.lua"), b"own");
    assert_eq!(backup("changed.lua"), b"mine");
    assert_eq!(
        read_bytes(&dir.at("automation/autoload/changed.lua")),
        b"new"
    );
    assert!(!dir.at("automation/autoload/kara-templater.lua").exists());
    assert_eq!(read_bytes(&dir.at("dictionaries/en_US.dic")), b"new");
    assert_eq!(read_bytes(&dir.at("dictionaries/de_DE.dic")), b"mine");
    assert_eq!(
        reset_automation_folder(folder.root(), TODAY).outcome,
        AutomationResetOutcome::None
    );
}

#[test]
fn a_folder_without_a_record_of_copied_scripts_keeps_its_scripts() {
    let dir = TempDir::new("no-record");
    fs::create_dir_all(dir.root()).unwrap();
    fill_user_folder(&dir);
    fs::remove_file(dir.at(".bundled-files")).unwrap();

    let report = reset_automation_folder(&dir.root(), TODAY);
    assert_eq!(report.outcome, AutomationResetOutcome::None);
    assert_eq!(
        read_bytes(&dir.at("automation/autoload/mine.lua")),
        b"-- mine"
    );
    assert!(dir.at("config/l0.DependencyControl.json").exists());
    assert!(dir.at(".automation-reset").exists());
}

#[test]
fn a_failed_move_leaves_everything_and_retries() {
    #[cfg(unix)]
    {
        if !can_deny_writes() {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("failed-move");
        fs::create_dir_all(dir.root()).unwrap();
        fill_user_folder(&dir);

        let automation = dir.at("automation");
        let orig_perms = fs::metadata(&automation).unwrap().permissions();
        fs::set_permissions(&automation, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = reset_automation_folder(&dir.root(), TODAY);
        fs::set_permissions(&automation, orig_perms).unwrap();

        assert_eq!(failed.outcome, AutomationResetOutcome::Failed);
        assert!(!failed.reason.is_empty());
        assert!(failed.moved.is_empty());
        assert!(!failed.backup.exists());
        assert_eq!(
            read_bytes(&dir.at("automation/autoload/mine.lua")),
            b"-- mine"
        );
        assert!(dir.at("config/l0.DependencyControl.json").exists());
        assert!(!dir.at(".automation-reset").exists());

        assert_eq!(
            reset_automation_folder(&dir.root(), TODAY).outcome,
            AutomationResetOutcome::Moved
        );
    }
}

#[test]
fn only_seeded_files_are_deleted_without_a_backup() {
    let dir = TempDir::new("seeded");
    fs::create_dir_all(dir.root()).unwrap();

    let templater = b"-- kara-templater 1";
    let karaskel = b"-- karaskel 1";
    write_file(&dir.at("automation/autoload/kara-templater.lua"), templater);
    write_file(&dir.at("automation/include/karaskel.lua"), karaskel);
    let record = format!(
        "0 *\n{} automation/autoload/kara-templater.lua\n{} automation/include/karaskel.lua\n",
        sha256_hex(templater),
        sha256_hex(karaskel)
    );
    write_file(&dir.at(".bundled-files"), record.as_bytes());
    write_file(&dir.at("config/l0.DependencyControl.json"), b"{}");

    let report = reset_automation_folder(&dir.root(), TODAY);
    assert_eq!(report.outcome, AutomationResetOutcome::Cleared);
    assert!(report.backup.as_os_str().is_empty());
    assert!(!dir.backup("").exists());
    assert!(is_dir_empty(&dir.at("automation")));
    assert!(dir.at("config/l0.DependencyControl.json").exists());
    assert!(dir.at(".automation-reset").exists());
}

#[test]
fn the_plan_queues_managed_scripts_only() {
    let dir = TempDir::new("plan");
    let file = dir.path.join("l0.DependencyControl.json");
    let doc = json!({
        "macros": {
            "arch.GitSigns": {
                "recordType": "managed",
                "feed": "https://example.invalid/feed.json",
                "name": "Git Signs",
                "version": "0.0.1"
            },
            "test.Unmanaged": {
                "recordType": "unmanaged",
                "feed": null,
                "name": "A script",
                "version": "0.0.1"
            },
            "test.NoFeed": {
                "recordType": "managed",
                "feed": null,
                "name": "A script",
                "version": "0.0.1"
            },
            "a-mo.Aegisub-Motion": {
                "recordType": "managed",
                "feed": "https://example.invalid/feed.json",
                "name": "A script",
                "version": "0.0.1"
            },
            "arch.Line2Fbf": {
                "recordType": "managed",
                "feed": "https://example.invalid/feed.json",
                "name": "A script",
                "version": "0.0.1"
            }
        },
        "modules": {
            "l0.Functional": {
                "recordType": "managed",
                "feed": "https://example.invalid/feed.json",
                "name": "A script",
                "version": "0.0.1"
            }
        }
    });
    write_file(&file, serde_json::to_string(&doc).unwrap().as_bytes());

    let plan = reinstall_plan(&file, &["a-mo.Aegisub-Motion"]);
    assert_eq!(plan.queued.len(), 1);
    assert_eq!(plan.queued[0].namespace, "arch.GitSigns");
    assert_eq!(plan.queued[0].name, "Git Signs");
    assert_eq!(plan.queued[0].feed, "https://example.invalid/feed.json");
    assert_eq!(plan.built_in.len(), 1);
    assert_eq!(plan.built_in[0].namespace, "arch.Line2Fbf");
}

#[test]
fn a_missing_or_corrupt_config_plans_nothing() {
    let dir = TempDir::new("corrupt-plan");
    let file = dir.path.join("l0.DependencyControl.json");

    let missing = reinstall_plan(&file, &[]);
    assert!(missing.queued.is_empty());
    assert!(missing.built_in.is_empty());

    write_file(&file, b"{not json");
    let corrupt = reinstall_plan(&file, &[]);
    assert!(corrupt.queued.is_empty());
    assert!(corrupt.built_in.is_empty());
}

#[test]
fn each_built_in_script_names_a_command() {
    let natives = native_scripts();
    let recommended = recommended_script_specs();
    assert!(!natives.is_empty());
    assert!(!recommended.is_empty());

    let mut native_namespaces = BTreeSet::new();
    for native in natives {
        assert!(
            native_namespaces.insert(native.namespace),
            "duplicate native script namespace: {}",
            native.namespace
        );
        let id = hotkey_id_of(native.command)
            .unwrap_or_else(|| panic!("unknown native script command: {}", native.command));
        assert_ne!(id, 0, "zero hotkey id for {}", native.command);
        assert_eq!(hotkey_symbol(id), Some(native.command));
        assert!(
            recommended
                .iter()
                .all(|spec| spec.namespace != native.namespace),
            "native script {} must not also appear in recommended scripts",
            native.namespace
        );
    }

    let mut recommended_namespaces = BTreeSet::new();
    let mut macros = Map::new();
    for native in natives {
        macros.insert(
            native.namespace.to_owned(),
            json!({
                "recordType": "managed",
                "feed": "https://example.invalid/feed.json",
                "name": native.namespace,
                "version": "1.0.0"
            }),
        );
    }
    for spec in recommended {
        assert!(
            recommended_namespaces.insert(spec.namespace),
            "duplicate recommended script namespace: {}",
            spec.namespace
        );
        macros.insert(
            spec.namespace.to_owned(),
            json!({
                "recordType": "managed",
                "feed": spec.feed,
                "name": spec.name,
                "version": "1.0.0"
            }),
        );
    }

    let dir = TempDir::new("native-vs-recommended");
    let file = dir.path.join("l0.DependencyControl.json");
    let doc = Value::Object(Map::from_iter([(
        "macros".to_owned(),
        Value::Object(macros),
    )]));
    write_file(&file, serde_json::to_string(&doc).unwrap().as_bytes());

    let plan = reinstall_plan(&file, &[]);
    assert_eq!(plan.built_in.len(), natives.len());
    assert_eq!(plan.queued.len(), recommended.len());
    assert_eq!(
        plan.built_in
            .iter()
            .map(|item| item.namespace)
            .collect::<BTreeSet<_>>(),
        native_namespaces
    );
    assert_eq!(
        plan.queued
            .iter()
            .map(|item| item.namespace.as_str())
            .collect::<BTreeSet<_>>(),
        recommended_namespaces
    );
}
