#![forbid(unsafe_code)]

use hikari_automation::{
    AUTOMATION_RESET_VERSION, AutomationResetOutcome, BUNDLED_MANIFEST_NAME, ResetDate,
    automation_reset_due, reinstall_plan, reset_automation_folder, seed_bundled_automation,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const TODAY: ResetDate = ResetDate::new(2026, 11, 12);
const TOMORROW: ResetDate = ResetDate::new(2026, 11, 13);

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
}

#[cfg(unix)]
fn can_deny_writes() -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self")
        .map(|m| m.uid() != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn can_deny_writes() -> bool {
    false
}

// parity: AutomationResetTests::theGateIsTheTemplaterRelease
#[test]
fn the_gate_is_the_templater_release() {
    assert!(!automation_reset_due(false, "0.1.0-beta.4"));
    assert!(!automation_reset_due(true, "0.1.0-beta.3"));
    assert!(automation_reset_due(true, AUTOMATION_RESET_VERSION));
    assert!(automation_reset_due(true, "0.1.0-beta.10"));
    assert!(automation_reset_due(true, "0.1.0"));
    assert!(!automation_reset_due(true, "not a version"));
}

// parity: AutomationResetTests::theFirstRunMovesEverythingAndRecordsIt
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

// parity: AutomationResetTests::theSecondRunDoesNothing
#[test]
fn the_second_run_does_nothing() {
    let dir = TempDir::new("second");
    fs::create_dir_all(dir.root()).unwrap();
    fill_user_folder(&dir);

    assert_eq!(
        reset_automation_folder(&dir.root(), TODAY).outcome,
        AutomationResetOutcome::Moved
    );
    write_file(&dir.at("automation/autoload/new.lua"), b"-- new");
    let again = reset_automation_folder(&dir.root(), TOMORROW);
    assert_eq!(again.outcome, AutomationResetOutcome::None);
    assert!(dir.at("automation/autoload/new.lua").exists());
    assert!(!dir.at("automation-backup-2026-11-13").exists());
}

// parity: AutomationResetTests::anEmptyOrMissingFolderIsLeftAndRecorded
#[test]
fn an_empty_or_missing_folder_is_left_and_recorded() {
    let dir = TempDir::new("empty");
    fs::create_dir_all(dir.root()).unwrap();

    assert_eq!(
        reset_automation_folder(&dir.root(), TODAY).outcome,
        AutomationResetOutcome::None
    );
    assert!(dir.at(".automation-reset").exists());
    fs::remove_file(dir.at(".automation-reset")).unwrap();

    fs::create_dir_all(dir.at("automation")).unwrap();
    write_file(&dir.at("config/l0.DependencyControl.json"), b"{}");
    assert_eq!(
        reset_automation_folder(&dir.root(), TODAY).outcome,
        AutomationResetOutcome::None
    );
    assert!(dir.at("config/l0.DependencyControl.json").exists());
    assert!(!dir.backup("").exists());
}

// parity: AutomationResetTests::aTakenBackupNameGetsANumber
#[test]
fn a_taken_backup_name_gets_a_number() {
    let dir = TempDir::new("taken");
    fs::create_dir_all(dir.root()).unwrap();
    fill_user_folder(&dir);

    fs::create_dir_all(dir.backup("")).unwrap();
    fs::create_dir_all(dir.backup("-2")).unwrap();

    let report = reset_automation_folder(&dir.root(), TODAY);
    assert_eq!(report.outcome, AutomationResetOutcome::Moved);
    assert_eq!(report.backup, dir.backup("-3"));
    assert!(is_dir_empty(&dir.backup("")));
}

// parity: AutomationResetTests::aFailedMoveLeavesEverythingAndRetries
#[test]
fn a_failed_move_leaves_everything_and_retries() {
    if !can_deny_writes() {
        return;
    }
    #[cfg(unix)]
    {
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

// parity: AutomationResetTests::aFailedConfigMovePutsTheAutomationFolderBack
#[test]
fn a_failed_config_move_puts_the_automation_folder_back() {
    if !can_deny_writes() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("failed-config");
        fs::create_dir_all(dir.root()).unwrap();
        fill_user_folder(&dir);

        let config = dir.at("config");
        let orig_perms = fs::metadata(&config).unwrap().permissions();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = reset_automation_folder(&dir.root(), TODAY);
        fs::set_permissions(&config, orig_perms).unwrap();

        assert_eq!(failed.outcome, AutomationResetOutcome::Failed);
        assert_eq!(
            read_bytes(&dir.at("automation/autoload/mine.lua")),
            b"-- mine"
        );
        assert!(dir.at("config/l0.DependencyControl.json").exists());
        assert!(!failed.backup.exists());
        assert!(!dir.at(".automation-reset").exists());
    }
}

// parity: AutomationResetTests::onlySeededFilesAreDeletedWithoutABackup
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

    let program = dir.path.join("program");
    let new_karaskel = b"-- karaskel 2";
    write_file(
        &program.join("Automation/automation/Include/karaskel.lua"),
        new_karaskel,
    );
    let manifest = format!(
        "{} Automation/automation/Include/karaskel.lua\n",
        sha256_hex(new_karaskel)
    );
    write_file(&program.join(BUNDLED_MANIFEST_NAME), manifest.as_bytes());
    seed_bundled_automation(&dir.root(), &program);

    assert_eq!(
        read_bytes(&dir.at("automation/include/karaskel.lua")),
        new_karaskel
    );
    assert!(!dir.at("automation/autoload/kara-templater.lua").exists());
}

// parity: AutomationResetTests::aChangedSeededFileMovesTheWholeFolder
#[test]
fn a_changed_seeded_file_moves_the_whole_folder() {
    let dir = TempDir::new("changed-seeded");
    fs::create_dir_all(dir.root()).unwrap();

    let karaskel = b"-- karaskel 1";
    write_file(
        &dir.at("automation/include/karaskel.lua"),
        b"-- karaskel 1 edited",
    );
    write_file(&dir.at("automation/autoload/kara-templater.lua"), b"-- t");
    let record = format!(
        "0 *\n{} automation/include/karaskel.lua\n{} automation/autoload/kara-templater.lua\n",
        sha256_hex(karaskel),
        sha256_hex(b"-- t")
    );
    write_file(&dir.at(".bundled-files"), record.as_bytes());

    let report = reset_automation_folder(&dir.root(), TODAY);
    assert_eq!(report.outcome, AutomationResetOutcome::Moved);
    assert_eq!(
        read_bytes(&dir.backup("/automation/include/karaskel.lua")),
        b"-- karaskel 1 edited"
    );
    assert_eq!(
        read_bytes(&dir.backup("/automation/autoload/kara-templater.lua")),
        b"-- t"
    );
}

// parity: AutomationResetTests::thePlanQueuesManagedScriptsOnly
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

// parity: AutomationResetTests::aMissingOrCorruptConfigPlansNothing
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
