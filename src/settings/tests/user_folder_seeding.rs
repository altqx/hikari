#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_settings::{MANIFEST_NAME, OldAppFolders, UserFolder, UserFolderEnv};
use sha2::{Digest, Sha256};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-user-folder-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, rel: &str) -> PathBuf {
        let mut p = self.0.clone();
        for seg in rel.split('/') {
            if !seg.is_empty() {
                p.push(seg);
            }
        }
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkpath");
    }
    fs::write(path, bytes).expect("write");
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn bundle(program: &Path, files: &[(&str, &[u8])]) {
    let mut manifest = String::new();
    for &(rel, bytes) in files {
        let mut dest = program.to_path_buf();
        for seg in rel.split('/') {
            dest.push(seg);
        }
        write_file(&dest, bytes);
        manifest.push_str(&format!("{} {rel}\n", sha256_hex(bytes)));
    }
    write_file(&program.join(MANIFEST_NAME), manifest.as_bytes());
}

fn entries(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(base: &Path, cur: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(cur) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let rel = p
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
            if p.is_dir() {
                walk(base, &p, out);
            }
        }
    }
    walk(root, root, &mut out);
    out.sort();
    out
}

fn names_ignore_case(folder: &Path) -> bool {
    let probe = folder.join("case-probe");
    write_file(&probe, b"");
    let blind = folder.join("CASE-PROBE").exists();
    let _ = fs::remove_file(&probe);
    blind
}

// parity: UserFolderTests::bundledPathsMapIntoTheLayout
#[test]
fn bundled_paths_map_into_the_layout() {
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Autoload/strip-tags.lua").as_deref(),
        Some("automation/autoload/strip-tags.lua")
    );
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Include/l0/DependencyControl.moon")
            .as_deref(),
        Some("automation/include/l0/DependencyControl.moon")
    );
    assert_eq!(
        UserFolder::seeded_path("Dictionary/en_US.dic").as_deref(),
        Some("dictionaries/en_US.dic")
    );
    assert_eq!(
        UserFolder::seeded_path("Dictionary/en_US.aff").as_deref(),
        Some("dictionaries/en_US.aff")
    );
    assert_eq!(
        UserFolder::seeded_path("Dictionary/unidic-lite/sys.dic"),
        None
    );
    assert_eq!(UserFolder::seeded_path("Dictionary/README"), None);
    assert_eq!(UserFolder::seeded_path("Themes/Dark.txt"), None);
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Autoload/"),
        None
    );
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Include/../../../evil.lua"),
        None
    );
}

// parity: UserFolderTests::seedingCopiesUpdatesAndKeeps
#[test]
fn seeding_copies_updates_and_keeps() {
    let program = TempDir::new("seed-prog");
    let user = TempDir::new("seed-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let a = "Automation/automation/Autoload/a.lua";
    let b = "Automation/automation/Include/l0/b.moon";
    let dic = "Dictionary/en_US.dic";
    bundle(program.path(), &[(a, b"a 1"), (b, b"b 1"), (dic, b"dic 1")]);

    let r = folder.seed(program.path());
    assert_eq!(
        r.copied,
        vec![
            "automation/autoload/a.lua",
            "automation/include/l0/b.moon",
            "dictionaries/en_US.dic"
        ]
    );
    assert!(r.updated.is_empty() && r.kept.is_empty() && r.failed.is_empty());
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"a 1"
    );
    assert_eq!(
        fs::read(user.join("dictionaries/en_US.dic")).unwrap(),
        b"dic 1"
    );

    fs::remove_file(user.join("automation/include/l0/b.moon")).unwrap();
    write_file(&user.join("automation/autoload/a.lua"), b"mine");
    let r = folder.seed(program.path());
    assert_eq!(r.copied, vec!["automation/include/l0/b.moon"]);
    assert!(r.updated.is_empty() && r.kept.is_empty());
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"mine"
    );

    bundle(program.path(), &[(a, b"a 2"), (b, b"b 2"), (dic, b"dic 2")]);
    let r = folder.seed(program.path());
    assert!(r.copied.is_empty());
    assert_eq!(
        r.updated,
        vec!["automation/include/l0/b.moon", "dictionaries/en_US.dic"]
    );
    assert_eq!(r.kept, vec!["automation/autoload/a.lua"]);
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"mine"
    );
    assert_eq!(
        fs::read(user.join("automation/include/l0/b.moon")).unwrap(),
        b"b 2"
    );
    assert_eq!(
        fs::read(user.join("dictionaries/en_US.dic")).unwrap(),
        b"dic 2"
    );

    let r = folder.seed(program.path());
    assert!(r.copied.is_empty() && r.updated.is_empty() && r.kept.is_empty());

    write_file(&user.join("automation/autoload/a.lua"), b"a 3");
    bundle(program.path(), &[(a, b"a 3"), (b, b"b 2"), (dic, b"dic 2")]);
    let r = folder.seed(program.path());
    assert!(r.copied.is_empty() && r.updated.is_empty() && r.kept.is_empty());
    bundle(program.path(), &[(a, b"a 4"), (b, b"b 2"), (dic, b"dic 2")]);
    let r = folder.seed(program.path());
    assert_eq!(r.updated, vec!["automation/autoload/a.lua"]);
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"a 4"
    );
}

// parity: UserFolderTests::aLargeReadOnlyBundledFileSeedsWhole
#[test]
fn a_large_read_only_bundled_file_seeds_whole() {
    let program = TempDir::new("ro-prog");
    let user = TempDir::new("ro-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let dic = "Dictionary/en_GB.dic";
    let mut words = Vec::new();
    let mut i = 0;
    while words.len() < 300_000 {
        words.extend_from_slice(format!("word{i}\n").as_bytes());
        i += 1;
    }
    bundle(program.path(), &[(dic, &words)]);
    let bundled = program.join(dic);
    let orig_perms = fs::metadata(&bundled).unwrap().permissions();
    let mut ro = orig_perms.clone();
    ro.set_readonly(true);
    fs::set_permissions(&bundled, ro).unwrap();

    let r = folder.seed(program.path());
    fs::set_permissions(&bundled, orig_perms).unwrap();
    assert_eq!(r.copied, vec!["dictionaries/en_GB.dic"]);
    let seeded = user.join("dictionaries/en_GB.dic");
    assert_eq!(fs::read(&seeded).unwrap(), words);
    assert!(!fs::metadata(&seeded).unwrap().permissions().readonly());
    assert!(!user.join("dictionaries/en_GB.dic.hikari-part").exists());
}

// parity: UserFolderTests::aFileTheBundleDroppedGoesUnlessChanged
#[test]
fn a_file_the_bundle_dropped_goes_unless_changed() {
    let program = TempDir::new("drop-prog");
    let user = TempDir::new("drop-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let a = "Automation/automation/Include/l0/DependencyControl/FileOps.moon";
    let b = "Automation/automation/Include/mine.lua";
    let c = "Automation/automation/Include/kept.lua";
    bundle(program.path(), &[(a, b"a"), (b, b"b"), (c, b"c")]);
    assert_eq!(folder.seed(program.path()).copied.len(), 3);

    write_file(&user.join("automation/include/mine.lua"), b"changed");
    fs::remove_file(program.join(a)).unwrap();
    fs::remove_file(program.join(b)).unwrap();
    bundle(program.path(), &[(c, b"c")]);

    let r = folder.seed(program.path());
    assert_eq!(
        r.removed,
        vec!["automation/include/l0/DependencyControl/FileOps.moon"]
    );
    assert!(r.failed.is_empty() && r.kept.is_empty());
    assert!(
        !user
            .join("automation/include/l0/DependencyControl/FileOps.moon")
            .exists()
    );
    assert_eq!(
        fs::read(user.join("automation/include/mine.lua")).unwrap(),
        b"changed"
    );
    assert_eq!(
        fs::read(user.join("automation/include/kept.lua")).unwrap(),
        b"c"
    );

    bundle(program.path(), &[(b, b"b 2"), (c, b"c")]);
    let r = folder.seed(program.path());
    assert_eq!(r.kept, vec!["automation/include/mine.lua"]);
    assert_eq!(
        fs::read(user.join("automation/include/mine.lua")).unwrap(),
        b"changed"
    );
}

// parity: UserFolderTests::aFailedUpdateIsRetried
#[test]
fn a_failed_update_is_retried() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let program = TempDir::new("retry-prog");
        let user = TempDir::new("retry-user");
        let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
        let a = "Automation/automation/Include/BM/BadMutex/a.so";
        bundle(program.path(), &[(a, b"a 1")]);
        assert_eq!(folder.seed(program.path()).copied.len(), 1);
        bundle(program.path(), &[(a, b"a 2")]);

        let locked = user.join("automation/include/BM/BadMutex");
        let orig = fs::metadata(&locked).unwrap().permissions();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let probe = locked.join("probe");
        if fs::write(&probe, b"").is_ok() {
            let _ = fs::remove_file(&probe);
            let _ = fs::set_permissions(&locked, orig);
            return;
        }
        let r = folder.seed(program.path());
        fs::set_permissions(&locked, orig).unwrap();
        assert_eq!(r.failed, vec!["automation/include/BM/BadMutex/a.so"]);
        let r = folder.seed(program.path());
        assert_eq!(r.updated, vec!["automation/include/BM/BadMutex/a.so"]);
        assert_eq!(
            fs::read(user.join("automation/include/BM/BadMutex/a.so")).unwrap(),
            b"a 2"
        );
    }
}

// parity: UserFolderTests::aFileTheSeedingDidNotBringIsKept
#[test]
fn a_file_the_seeding_did_not_bring_is_kept() {
    let program = TempDir::new("unbrought-prog");
    let user = TempDir::new("unbrought-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    write_file(
        &user.join("automation/include/l0/DependencyControl.moon"),
        b"updated by DepCtrl",
    );
    bundle(
        program.path(),
        &[(
            "Automation/automation/Include/l0/DependencyControl.moon",
            b"bundled",
        )],
    );
    let r = folder.seed(program.path());
    assert_eq!(r.kept, vec!["automation/include/l0/DependencyControl.moon"]);
    assert_eq!(
        fs::read(user.join("automation/include/l0/DependencyControl.moon")).unwrap(),
        b"updated by DepCtrl"
    );
}

// parity: UserFolderTests::withoutAManifestNothingIsSeeded
#[test]
fn without_a_manifest_nothing_is_seeded() {
    let program = TempDir::new("nomanifest-prog");
    let user = TempDir::new("nomanifest-user");
    write_file(&program.join("Automation/automation/Autoload/a.lua"), b"a");
    let folder = UserFolder::new(user.join("u"), user.join("cache"));
    let r = folder.seed(program.path());
    assert!(r.copied.is_empty() && r.failed.is_empty());
    assert!(!folder.root().exists());
}

// parity: UserFolderTests::aUserFolderWithSettingsIsRecordedAsMovedInto
#[test]
fn a_user_folder_with_settings_is_recorded_as_moved_into() {
    let home = TempDir::new("with-settings");
    let config = home.join("old-config");
    let folder = UserFolder::new(home.join("user"), home.join("cache"));
    write_file(&folder.settings_file(), b"mine");
    write_file(&config.join("hikari.ini"), b"older");
    let old = OldAppFolders {
        config: Some(config.clone()),
        data: None,
    };
    assert!(folder.move_in(&old, false).from.is_empty());
    fs::remove_file(folder.settings_file()).unwrap();
    assert!(folder.move_in(&old, false).from.is_empty());
    assert_eq!(fs::read(config.join("hikari.ini")).unwrap(), b"older");
}

// parity: UserFolderTests::windowsLeftOversAreNamedOld
#[test]
fn windows_left_overs_are_named_old() {
    let home = TempDir::new("win-old");
    let env = UserFolderEnv {
        windows: true,
        app_data: Some(home.join("Roaming").to_string_lossy().into_owned()),
        local_app_data: Some(home.join("Local").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let folder = UserFolder::locate(&env);
    let old = OldAppFolders::of(&env);
    let old_cfg = old.config.clone().unwrap();
    let old_data = old.data.clone().unwrap();
    assert_eq!(old_data, folder.root().join("HikariSub"));

    let scripts = old_data.join("Automation").join("automation");
    write_file(&old_cfg.join("hikari.ini"), b"settings");
    write_file(
        &old_data.join("Recovery").join("sessions").join("s.json"),
        b"session",
    );
    write_file(
        &scripts
            .join("include")
            .join("l0")
            .join("DependencyControl.moon"),
        b"0.8.1",
    );

    let r = folder.move_in(&old, false);
    assert_eq!(r.from, vec![old_cfg.clone(), old_data.clone()]);
    let renamed = folder.root().join("old-HikariSub");
    let expected_kept = renamed
        .join("Automation")
        .join("automation")
        .join("include")
        .join("l0")
        .join("DependencyControl.moon");
    assert_eq!(r.kept_back, vec![expected_kept.clone()]);
    assert_eq!(fs::read(&expected_kept).unwrap(), b"0.8.1");
    assert!(!old_data.exists());
    assert_eq!(
        fs::read(folder.recovery().join("sessions").join("s.json")).unwrap(),
        b"session"
    );
    assert_eq!(
        fs::read(folder.root().join("hikari.ini")).unwrap(),
        b"settings"
    );

    let other = TempDir::new("win-clean");
    let env2 = UserFolderEnv {
        windows: true,
        app_data: Some(other.join("Roaming").to_string_lossy().into_owned()),
        local_app_data: Some(other.join("Local").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let clean = UserFolder::locate(&env2);
    write_file(
        &clean
            .root()
            .join("HikariSub")
            .join("Recovery")
            .join("s.json"),
        b"session",
    );
    assert!(
        clean
            .move_in(&OldAppFolders::of(&env2), false)
            .kept_back
            .is_empty()
    );
    assert_eq!(
        entries(clean.root()),
        vec![".old-folders", "recovery", "recovery/s.json"]
    );
}

// parity: UserFolderTests::aPortableCopyNamesTheEarlierSettings
#[test]
fn a_portable_copy_names_the_earlier_settings() {
    let home = TempDir::new("portable");
    let config = home.join("old-config");
    let data = home.join("old-data");
    write_file(&config.join("hikari.ini"), b"settings");
    write_file(&data.join("Recovery/s.json"), b"session");
    let folder = UserFolder::new(home.join("program/user"), home.join("cache"));
    let old = OldAppFolders {
        config: Some(config.clone()),
        data: Some(data.clone()),
    };
    let r = folder.move_in(&old, true);
    assert!(r.from.is_empty() && r.left_over.is_empty());
    assert_eq!(r.earlier_settings.as_deref(), Some(config.as_path()));
    assert_eq!(fs::read(config.join("hikari.ini")).unwrap(), b"settings");
    assert_eq!(fs::read(data.join("Recovery/s.json")).unwrap(), b"session");
    assert!(!folder.settings_file().exists());

    let r = folder.move_in(&old, true);
    assert!(r.earlier_settings.is_none());

    let fresh = UserFolder::new(home.join("fresh/user"), home.join("cache"));
    let missing = OldAppFolders {
        config: Some(home.join("none")),
        data: Some(data),
    };
    assert!(fresh.move_in(&missing, true).earlier_settings.is_none());
}

// parity: UserFolderTests::emptyOrMissingOldFoldersMoveNothing
#[test]
fn empty_or_missing_old_folders_move_nothing() {
    let home = TempDir::new("empty-old");
    let config = home.join("config/HikariSub/HikariSub");
    let data = home.join("data/HikariSub/HikariSub");
    let folder = UserFolder::new(home.join("config/hikarisub"), home.join("cache/hikarisub"));
    let old = OldAppFolders {
        config: Some(config.clone()),
        data: Some(data.clone()),
    };
    let r = folder.move_in(&old, false);
    assert!(r.from.is_empty() && r.left_over.is_empty());
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&data).unwrap();
    let r = folder.move_in(&old, false);
    assert!(r.from.is_empty() && r.left_over.is_empty());
    assert!(!config.exists() && !data.exists());
    assert!(!folder.root().exists());
}

// parity: UserFolderTests::mergedScriptFoldersKeepTheCopyThatWasUsed
#[test]
fn merged_script_folders_keep_the_copy_that_was_used() {
    let home = TempDir::new("merged-scripts");
    if names_ignore_case(home.path()) {
        return;
    }
    let data = home.join("old-data");
    let scripts = data.join("Automation/automation");
    write_file(&scripts.join("Autoload/s.lua"), b"shadowed");
    write_file(&scripts.join("autoload/s.lua"), b"used");
    write_file(&scripts.join("Include/m.lua"), b"used");
    write_file(&scripts.join("include/m.lua"), b"shadowed");
    let folder = UserFolder::new(home.join("user"), home.join("cache"));
    let r = folder.move_in(
        &OldAppFolders {
            config: None,
            data: Some(data),
        },
        false,
    );
    assert_eq!(
        fs::read(folder.root().join("automation/autoload/s.lua")).unwrap(),
        b"used"
    );
    assert_eq!(
        fs::read(folder.root().join("automation/include/m.lua")).unwrap(),
        b"used"
    );
    assert_eq!(
        r.left_over,
        vec![
            scripts.join("Autoload/s.lua"),
            scripts.join("include/m.lua")
        ]
    );
}

// parity: UserFolderTests::aNameTheUserFolderHasIsLeftBehind
#[test]
fn a_name_the_user_folder_has_is_left_behind() {
    let home = TempDir::new("left-behind");
    let config = home.join("old-config");
    let data = home.join("old-data");
    write_file(&config.join("hikari.ini"), b"settings");
    write_file(&config.join("Rules.txt"), b"old rules");
    write_file(&data.join("Automation/automation/Autoload/a.lua"), b"old a");
    write_file(&data.join("Automation/automation/Autoload/b.lua"), b"old b");

    let folder = UserFolder::new(home.join("user"), home.join("cache"));
    write_file(&folder.root().join("Rules.txt"), b"new rules");
    write_file(&folder.root().join("automation/autoload/a.lua"), b"new a");

    let r = folder.move_in(
        &OldAppFolders {
            config: Some(config.clone()),
            data: Some(data.clone()),
        },
        false,
    );
    assert_eq!(
        r.left_over,
        vec![
            config.join("Rules.txt"),
            data.join("Automation/automation/Autoload/a.lua")
        ]
    );
    assert_eq!(
        fs::read(folder.root().join("Rules.txt")).unwrap(),
        b"new rules"
    );
    assert_eq!(
        fs::read(folder.root().join("automation/autoload/a.lua")).unwrap(),
        b"new a"
    );
    assert_eq!(
        fs::read(folder.root().join("automation/autoload/b.lua")).unwrap(),
        b"old b"
    );
    assert_eq!(
        fs::read(folder.root().join("hikari.ini")).unwrap(),
        b"settings"
    );
    assert_eq!(fs::read(config.join("Rules.txt")).unwrap(), b"old rules");
}

#[test]
fn tampered_seed_record_and_oversized_manifest_cannot_escape_user_folder() {
    let sandbox = TempDir::new("seed-escape");
    let program = TempDir::new("seed-escape-prog");
    let user_root = sandbox.join("user");
    fs::create_dir_all(&user_root).unwrap();
    let outside = sandbox.join("outside.txt");
    write_file(&outside, b"do not delete");

    let outside_hash = sha256_hex(b"do not delete");
    let tampered = format!(
        "0000000000000000000000000000000000000000000000000000000000000000 *\n\
         {outside_hash} ../outside.txt\n\
         {outside_hash} /etc/passwd\n\
         {outside_hash} C:\\Windows\\win.ini\n\
         {outside_hash} automation\\autoload\\bad.lua\n"
    );
    write_file(&user_root.join(".bundled-files"), tampered.as_bytes());
    bundle(
        program.path(),
        &[("Automation/automation/Autoload/ok.lua", b"ok")],
    );

    let folder = UserFolder::new(user_root.clone(), sandbox.join("cache"));
    let report = folder.seed(program.path());
    assert_eq!(report.copied, vec!["automation/autoload/ok.lua"]);
    assert!(report.removed.is_empty());
    assert_eq!(fs::read(&outside).unwrap(), b"do not delete");

    assert!(UserFolder::seeded_path("Automation/automation/Autoload/../escape.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/a\\b.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/a\0b.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/a//b.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/C:evil.lua").is_none());

    let huge_prog = TempDir::new("huge-manifest");
    write_file(
        &huge_prog.join(MANIFEST_NAME),
        &vec![b'a'; 1024 * 1024 + 64],
    );
    let huge_report = folder.seed(huge_prog.path());
    assert!(huge_report.copied.is_empty());
    assert!(huge_report.removed.is_empty());
}

#[test]
fn move_in_refuses_symlinks_pointing_outside_and_caps_depth() {
    let sandbox = TempDir::new("move-safety");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let config = sandbox.join("old-config");
        let data = sandbox.join("old-data");
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&data).unwrap();
        write_file(&config.join("hikari.ini"), b"ok");
        let outside = sandbox.join("outside");
        write_file(&outside.join("secret.txt"), b"keep outside");
        write_file(&outside.join("dir/nested.txt"), b"keep dir");
        symlink(outside.join("secret.txt"), config.join("link-file.txt")).unwrap();
        symlink(outside.join("dir"), config.join("link-dir")).unwrap();
        symlink(outside.join("dir"), data.join("Automation")).unwrap();

        let folder = UserFolder::new(sandbox.join("user"), sandbox.join("cache"));
        let report = folder.move_in(
            &OldAppFolders {
                config: Some(config.clone()),
                data: Some(data.clone()),
            },
            false,
        );
        assert!(report.left_over.contains(&config.join("link-file.txt")));
        assert!(report.left_over.contains(&config.join("link-dir")));
        assert!(report.left_over.contains(&data.join("Automation")));
        assert!(!folder.root().join("link-file.txt").exists());
        assert!(!folder.root().join("link-dir").exists());
        assert!(!folder.root().join("Automation").exists());
        assert_eq!(
            fs::read(outside.join("secret.txt")).unwrap(),
            b"keep outside"
        );
        assert_eq!(
            fs::read(outside.join("dir/nested.txt")).unwrap(),
            b"keep dir"
        );
        assert_eq!(fs::read(folder.root().join("hikari.ini")).unwrap(), b"ok");
    }

    let deep_root = sandbox.join("deep-config");
    let deep_user = UserFolder::new(sandbox.join("deep-user"), sandbox.join("deep-cache"));
    let mut src_cursor = deep_root.join("nest");
    let mut dst_cursor = deep_user.root().join("nest");
    for i in 0..70 {
        let seg = format!("d{i}");
        src_cursor = src_cursor.join(&seg);
        dst_cursor = dst_cursor.join(&seg);
    }
    write_file(&src_cursor.join("leaf.txt"), b"deep");
    fs::create_dir_all(&dst_cursor).unwrap();

    let deep_report = deep_user.move_in(
        &OldAppFolders {
            config: Some(deep_root),
            data: None,
        },
        false,
    );
    assert!(!deep_report.left_over.is_empty());
}
